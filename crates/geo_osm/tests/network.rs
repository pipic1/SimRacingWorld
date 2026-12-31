//! Tests de bout en bout contre un serveur HTTP local aux réponses écrites à la main,
//! conformes aux formats documentés d'Overpass, d'OSRM et d'Open-Elevation.

use geo_osm::{Config, Endpoints, GeoError, TileSource, download_area, snap_route};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, SystemTime},
};
use track_core::{
    FeatureKind, LatLon, MapFeature, RoofKind, SplinePoint, SurfaceType, TrackProject,
};

struct Request {
    path: String,
    user_agent: String,
    body: String,
}

type Handler = dyn Fn(&Request, usize) -> (u16, Vec<u8>) + Send + Sync;

/// Serveur minimal ; `handler` reçoit la requête et son rang.
struct Server {
    url: String,
    log: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    fn start(handler: impl Fn(&Request, usize) -> (u16, Vec<u8>) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let (handler, seen): (Arc<Handler>, _) = (Arc::new(handler), log.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, handler, seen) = (stream.unwrap(), handler.clone(), seen.clone());
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
                    let (mut user_agent, mut length) = (String::new(), 0);
                    loop {
                        line.clear();
                        reader.read_line(&mut line).unwrap();
                        let Some((name, value)) = line.trim().split_once(':') else { break };
                        match name.to_ascii_lowercase().as_str() {
                            "user-agent" => user_agent = value.trim().into(),
                            "content-length" => length = value.trim().parse().unwrap(),
                            _ => {}
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    let request =
                        Request { path, user_agent, body: String::from_utf8(body).unwrap() };
                    let rank = seen.lock().unwrap().len();
                    let (status, reply) = handler(&request, rank);
                    seen.lock().unwrap().push(request);
                    let head = format!(
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        reply.len()
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(&reply).unwrap();
                });
            }
        });
        Self { url, log }
    }

    fn hits(&self, path: &str) -> usize {
        self.log.lock().unwrap().iter().filter(|r| r.path.starts_with(path)).count()
    }
}

/// Configuration dirigée vers `server`, avec un cache neuf supprimé à la fin.
struct Fixture(Config);

impl Fixture {
    fn new(server: &Server) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("geo_osm-{}-{n}", std::process::id()));
        let url = &server.url;
        let mut cfg = Config::new(dir);
        cfg.retry_delay = Duration::from_millis(5);
        cfg.endpoints = Endpoints {
            overpass: vec![format!("{url}/overpass-a"), format!("{url}/overpass-b")],
            osrm: format!("{url}/osrm"),
            raster: format!("{url}/raster/{{z}}/{{x}}/{{y}}.png"),
            terrarium: format!("{url}/terrarium/{{z}}/{{x}}/{{y}}.png"),
            open_elevation: format!("{url}/lookup"),
            ign_elevation: String::new(),
            ign_ortho: String::new(),
            ign_features: String::new(),
            world_ortho: String::new(),
        };
        Self(cfg)
    }

    fn expire_cache(&self) {
        let old = SystemTime::now() - Duration::from_secs(400 * 86_400);
        let mut dirs: Vec<PathBuf> = vec![self.0.cache_dir.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
                }
            }
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0.cache_dir);
    }
}

const ORIGIN: LatLon = LatLon::new(45.870, 3.035);

fn project() -> TrackProject {
    let mut p = TrackProject::new("t", ORIGIN);
    let proj = p.projection();
    p.points = [[0.0, 0.0], [400.0, 0.0]].map(|xz| SplinePoint::new(proj.to_latlon(xz))).to_vec();
    p
}

fn terrarium_png(height: f32) -> Vec<u8> {
    let v = ((height + 32768.0) * 256.0) as u32;
    let img = image::RgbImage::from_pixel(
        256,
        256,
        image::Rgb([(v >> 16) as u8, (v >> 8) as u8, v as u8]),
    );
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Géométrie Overpass à partir de coordonnées locales.
fn geometry(pts: &[[f32; 2]]) -> serde_json::Value {
    let proj = project().projection();
    pts.iter()
        .map(|p| {
            let g = proj.to_latlon(*p);
            let round = |v: f64| (v * 1e7).round() / 1e7;
            serde_json::json!({ "lat": round(g.lat), "lon": round(g.lon) })
        })
        .collect()
}

fn overpass_reply() -> Vec<u8> {
    let node = project().projection().to_latlon([30.0, 30.0]);
    serde_json::json!({
        "version": 0.6,
        "generator": "Overpass API",
        "osm3s": { "copyright": "The data included in this document is from www.openstreetmap.org." },
        "elements": [
            { "type": "node", "id": 1, "lat": node.lat, "lon": node.lon, "tags": { "natural": "tree" } },
            { "type": "way", "id": 10, "nodes": [100, 101, 102],
              "tags": { "highway": "tertiary", "width": "5,8 m" },
              "geometry": geometry(&[[-100.0, 0.0], [200.0, 0.0], [500.0, 0.0]]) },
            // Carrefour aligné (nœud 101) : la simplification doit le garder.
            { "type": "way", "id": 11, "nodes": [101, 103],
              "tags": { "highway": "track", "tracktype": "grade3" },
              "geometry": geometry(&[[200.0, 0.0], [200.0, 3000.0]]) },
            { "type": "way", "id": 12, "nodes": [1, 2, 3, 4, 1],
              "tags": { "building": "house", "building:levels": "2", "roof:shape": "hipped" },
              "geometry": geometry(&[[50.0, 20.0], [60.0, 20.0], [60.0, 30.0], [50.0, 30.0], [50.0, 20.0]]) },
            { "type": "way", "id": 13, "nodes": [1, 2], "tags": { "barrier": "fence" },
              "geometry": geometry(&[[0.0, 50.0], [90.0, 50.0]]) },
            // Contour extérieur en deux tronçons de sens opposés, avec une clairière.
            { "type": "relation", "id": 20,
              "tags": { "type": "multipolygon", "landuse": "forest", "leaf_type": "needleleaved" },
              "members": [
                { "type": "way", "ref": 30, "role": "outer",
                  "geometry": geometry(&[[0.0, 100.0], [300.0, 100.0], [300.0, 300.0]]) },
                { "type": "way", "ref": 31, "role": "outer",
                  "geometry": geometry(&[[0.0, 100.0], [0.0, 300.0], [300.0, 300.0]]) },
                { "type": "way", "ref": 32, "role": "inner",
                  "geometry": geometry(&[[100.0, 150.0], [200.0, 150.0], [200.0, 250.0], [100.0, 250.0], [100.0, 150.0]]) }
              ] }
        ]
    })
    .to_string()
    .into_bytes()
}

fn find(features: &[MapFeature], id: i64) -> &MapFeature {
    features.iter().find(|f| f.osm_id == id).unwrap_or_else(|| panic!("{id} absent"))
}

/// Aire (m²) d'un anneau, trous déduits.
fn area(f: &MapFeature) -> f32 {
    let proj = project().projection();
    let p: Vec<_> = f.geometry.iter().map(|g| proj.to_local(*g)).collect();
    let twice: f32 = (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    twice.abs() * 0.5
}

#[test]
fn full_area_download_parses_osm_after_mirror_failover_then_serves_from_cache() {
    let server = Server::start(|r, _| match r.path.as_str() {
        "/overpass-a" => (429, b"rate limited".to_vec()),
        "/overpass-b" => (200, overpass_reply()),
        p if p.starts_with("/terrarium/") => (200, terrarium_png(812.5)),
        _ => (404, Vec::new()),
    });
    let fx = Fixture::new(&server);
    let mut p = project();
    let steps = Mutex::new(Vec::new());
    let data = download_area(&fx.0, &p, &|s| steps.lock().unwrap().push(s.fraction)).unwrap();
    assert!(data.warnings.is_empty(), "{:?}", data.warnings);
    let steps = steps.into_inner().unwrap();
    assert!(steps.is_sorted() && steps.last() == Some(&1.0));
    data.apply(&mut p);

    let grid = p.terrain.as_ref().unwrap();
    assert!(grid.heights.iter().all(|h| (h - 812.5).abs() < 0.01));
    assert!(grid.contains(-590.0, -590.0) && grid.contains(990.0, 590.0));

    let f = &p.features;
    let road = find(f, 10);
    assert!(
        matches!(road.kind, FeatureKind::Road { width, surface: SurfaceType::Asphalt } if (width - 5.8).abs() < 1e-4)
    );
    assert_eq!(road.geometry.len(), 3);
    let track = find(f, 11);
    assert!(matches!(track.kind, FeatureKind::Road { surface: SurfaceType::Gravel, .. }));
    assert_eq!(track.geometry[0], road.geometry[1], "le carrefour doit rester commun");
    assert!((p.projection().to_local(track.geometry[1])[1] - 500.0).abs() < 0.1, "découpe");
    assert!(matches!(
        find(f, 12).kind,
        FeatureKind::Building { height: 6.0, roof: RoofKind::Hipped, .. }
    ));
    assert_eq!(find(f, 12).geometry.len(), 4);
    assert_eq!(find(f, 1).kind, FeatureKind::Tree);
    assert!((area(find(f, 20)) - 50_000.0).abs() < 100.0, "{}", area(find(f, 20)));
    assert!(
        matches!(find(f, 13).kind, FeatureKind::Fence { .. }),
        "une clôture légère doit être classée Fence, pas Wall"
    );
    assert!(p.attributions.iter().any(|a| a.contains("OpenStreetMap")));
    assert!(p.attributions.iter().any(|a| a.contains("EU-DEM")));

    let before = server.log.lock().unwrap().len();
    download_area(&fx.0, &project(), &|_| {}).unwrap();
    assert_eq!(server.log.lock().unwrap().len(), before, "le second appel doit venir du cache");
    let log = server.log.lock().unwrap();
    assert!(log.iter().all(|r| r.user_agent.starts_with("SimRacingWorld/")));
    assert!(log.iter().any(|r| r.body.starts_with("data=%5Bout%3Ajson%5D")));
}

#[test]
fn partial_failure_keeps_the_terrain_and_total_failure_is_an_error() {
    let server = Server::start(|r, _| match r.path.as_str() {
        // Dépassement signalé par Overpass avec un statut 200.
        p if p.starts_with("/overpass") => (
            200,
            br#"{"elements":[],"remark":"runtime error: Query timed out in \"query\""}"#.to_vec(),
        ),
        p if p.starts_with("/terrarium/") => (200, terrarium_png(10.0)),
        _ => (404, Vec::new()),
    });
    let mut fx = Fixture::new(&server);
    let data = download_area(&fx.0, &project(), &|_| {}).unwrap();
    assert!(data.terrain.is_some() && data.features.is_none());
    assert_eq!(data.warnings.len(), 1);
    assert_eq!(server.hits("/overpass"), 6, "deux serveurs, trois séries");

    let other = Fixture::new(&server);
    fx.0.cache_dir = other.0.cache_dir.clone();
    fx.0.offline = true;
    assert!(matches!(download_area(&fx.0, &project(), &|_| {}), Err(GeoError::Offline)));
}

#[test]
fn open_elevation_replaces_missing_terrarium() {
    let server = Server::start(|r, _| match r.path.as_str() {
        "/lookup" => {
            let ask: serde_json::Value = serde_json::from_str(&r.body).unwrap();
            // Plan incliné vers l'est : 100 m par millième de degré.
            let results: Vec<_> = ask["locations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| {
                    let lon = l["longitude"].as_f64().unwrap();
                    serde_json::json!({ "latitude": l["latitude"], "longitude": lon,
                        "elevation": 500.0 + (lon - ORIGIN.lon) * 1e4 })
                })
                .collect();
            (200, serde_json::json!({ "results": results }).to_string().into_bytes())
        }
        p if p.starts_with("/overpass") => (200, br#"{"elements":[]}"#.to_vec()),
        _ => (403, Vec::new()),
    });
    let fx = Fixture::new(&server);
    let data = download_area(&fx.0, &project(), &|_| {}).unwrap();
    let grid = data.terrain.unwrap();
    let p = project().projection().to_latlon([300.0, 100.0]);
    let expected = 500.0 + (p.lon - ORIGIN.lon) as f32 * 1e4;
    assert!((grid.height(300.0, 100.0) - expected).abs() < 0.1);
    assert_eq!(data.warnings.len(), 1);
    assert!(data.terrain_attribution.unwrap().contains("Open-Elevation"));
}

#[test]
fn stale_tiles_are_refreshed_or_reused_when_the_server_fails() {
    let png = |tag: u8| [b"\x89PNG\r\n\x1a\n".as_slice(), &[tag]].concat();
    let server = Server::start(move |_, rank| match rank {
        0 => (200, png(1)),
        1 => (500, Vec::new()),
        2 => (200, b"<html>portail captif</html>".to_vec()),
        _ => (200, png(2)),
    });
    let fx = Fixture::new(&server);
    let tiles = TileSource::new(&fx.0);
    assert_eq!(tiles.fetch(14, 8330, 5840).unwrap(), png(1));
    assert_eq!(tiles.fetch(14, 8330, 5840).unwrap(), png(1));
    assert_eq!(server.hits("/raster/14/8330/5840.png"), 1);
    fx.expire_cache();
    assert_eq!(tiles.fetch(14, 8330, 5840).unwrap(), png(1), "erreur 500");
    assert_eq!(tiles.fetch(14, 8330, 5840).unwrap(), png(1), "contenu inattendu");
    assert_eq!(tiles.fetch(14, 8330, 5840).unwrap(), png(2));
    assert!(tiles.fetch(2, 4, 0).is_err());
}

#[test]
fn concurrent_fetches_of_one_tile_never_see_a_partial_file() {
    let body = [b"\x89PNG\r\n\x1a\n".to_vec(), vec![7; 300_000]].concat();
    let sent = body.clone();
    let server = Server::start(move |_, _| (200, sent.clone()));
    let fx = Fixture::new(&server);
    let tiles = TileSource::new(&fx.0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| (0..5).for_each(|_| assert_eq!(tiles.fetch(3, 1, 2).unwrap(), body)));
        }
    });
    assert_eq!(fs::read_dir(fx.0.cache_dir.join("tiles")).unwrap().count(), 1);
}

fn road(pts: &[[f32; 2]]) -> MapFeature {
    let proj = project().projection();
    MapFeature {
        osm_id: 1,
        kind: FeatureKind::Road { width: 5.0, surface: SurfaceType::Asphalt },
        geometry: pts.iter().map(|p| proj.to_latlon(*p)).collect(),
        name: None,
    }
}

#[test]
fn snapping_follows_embedded_roads_through_a_junction_without_network() {
    let server = Server::start(|_, _| (500, Vec::new()));
    let fx = Fixture::new(&server);
    let roads = [
        road(&[[0.0, 0.0], [200.0, 0.0], [400.0, 0.0]]),
        road(&[[200.0, 0.0], [200.0, 300.0]]),
        // Raccourci sans carrefour commun : inutilisable.
        road(&[[100.0, 10.0], [190.0, 290.0]]),
    ];
    let proj = project().projection();
    // Le deuxième point tombe près d'une impasse : pas de demi-tour dans le résultat.
    let way = [[10.0, 5.0], [215.0, -6.0], [208.0, 280.0]].map(|p| proj.to_latlon(p));
    let line = snap_route(&fx.0, &roads, &way).unwrap();
    let pts: Vec<_> = line.iter().map(|p| proj.to_local(*p)).collect();
    let length: f32 = pts.windows(2).map(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1])).sum();
    assert!((445.0..475.0).contains(&length), "{length} {pts:?}");
    for w in pts.windows(2) {
        let gap = (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]);
        assert!((9.0..=71.0).contains(&gap), "{gap}");
    }
    for p in &pts {
        assert!(p[1].abs() < 4.0 || (p[0] - 200.0).abs() < 4.0, "{p:?} hors de la route");
    }
    assert!(server.log.lock().unwrap().is_empty());
}

#[test]
fn snapping_falls_back_to_osrm() {
    let server = Server::start(|r, _| {
        assert!(r.path.contains("geometries=geojson"));
        if r.path.contains("3.900000") {
            return (400, br#"{"code":"NoRoute","message":"Impossible route"}"#.to_vec());
        }
        let line: Vec<_> = (0..50).map(|i| [3.035 + i as f64 * 1e-4, 45.87]).collect();
        let reply = serde_json::json!({
            "code": "Ok",
            "waypoints": [],
            "routes": [{ "distance": 388.0, "duration": 40.0, "legs": [],
                "geometry": { "type": "LineString", "coordinates": line } }]
        });
        (200, reply.to_string().into_bytes())
    });
    let fx = Fixture::new(&server);
    let end = LatLon::new(45.87, 3.0399);
    let line = snap_route(&fx.0, &[], &[ORIGIN, end]).unwrap();
    assert!((line[0].lon - 3.035).abs() < 1e-6 && (line[line.len() - 1].lon - 3.0399).abs() < 1e-6);
    assert!((6..12).contains(&line.len()));
    let far = LatLon::new(45.87, 3.9);
    assert!(matches!(snap_route(&fx.0, &[], &[ORIGIN, far]), Err(GeoError::NoRoute)));
}

#[test]
#[ignore]
fn live_endpoints_respond() {
    let dir = std::env::temp_dir().join(format!("geo_osm-live-{}", std::process::id()));
    let cfg = Config::new(&dir);
    let _cleanup = scopeguard(&dir);

    let tile = TileSource::new(&cfg).fetch(13, 4165, 2934).expect("tuile OSM");
    assert!(tile.len() > 100 && tile.starts_with(b"\x89PNG"), "tuile inattendue: {} o", tile.len());
    println!("tuile OSM OK ({} o)", tile.len());

    let a = LatLon::new(45.0641, 6.4079);
    let b = LatLon::new(45.0625, 6.4092);
    let route = snap_route(&cfg, &[], &[a, b]).expect("OSRM");
    assert!(route.len() >= 2, "itinéraire vide");
    println!("OSRM OK ({} points)", route.len());

    let mut p = TrackProject::new("galibier-test", a);
    p.points = vec![SplinePoint::new(a), SplinePoint::new(b)];
    let data = download_area(&cfg, &p, &|_| {}).expect("download_area");
    assert!(data.terrain.is_some(), "relief absent: {:?}", data.warnings);
    assert!(
        data.features.as_ref().is_some_and(|f| !f.is_empty()),
        "OSM absent: {:?}",
        data.warnings
    );
    println!(
        "download_area OK ({} éléments OSM, avertissements: {:?})",
        data.features.as_ref().unwrap().len(),
        data.warnings
    );

    fn scopeguard(path: &std::path::Path) -> impl Drop {
        struct Clean(PathBuf);
        impl Drop for Clean {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        Clean(path.to_owned())
    }
}

#[test]
#[ignore]
fn live_ign_and_imagery_france() {
    let dir = std::env::temp_dir().join(format!("geo_osm-ign-{}", std::process::id()));
    let cfg = Config::new(&dir);
    let _cleanup = scopeguard(&dir);

    // Le Monêtier-les-Bains (Hautes-Alpes) : village réel + route + relief alpin + BD ORTHO.
    let a = LatLon::new(44.9762, 6.5065);
    let b = LatLon::new(44.9742, 6.5105);
    let route = snap_route(&cfg, &[], &[a, b]).unwrap_or_else(|_| vec![a, b]);
    let mut p = TrackProject::new("monetier-test", a);
    p.points = route.into_iter().map(SplinePoint::new).collect();

    let data = download_area(&cfg, &p, &|_| {}).expect("download_area France");
    println!(
        "relief={:?} cell={:?} attr={:?} imagery={:?} features={:?} warnings={:?}",
        data.terrain.is_some(),
        data.terrain.as_ref().map(|t| t.cell),
        data.terrain_attribution,
        data.imagery.as_ref().map(|i| (i.dimensions, i.jpeg.len())),
        data.features.as_ref().map(|f| f.len()),
        data.warnings
    );

    let terrain = data.terrain.as_ref().expect("relief IGN présent");
    assert!(terrain.cell <= 3.0, "pas attendu <= 3 m, obtenu {}", terrain.cell);
    assert!(
        data.terrain_attribution.as_deref().is_some_and(|s| s.contains("IGN")),
        "attribution IGN attendue: {:?}",
        data.terrain_attribution
    );
    let img = data.imagery.as_ref().expect("orthophoto présente");
    assert!(img.is_consistent() && img.jpeg.len() > 10_000, "JPEG trop petit: {}", img.jpeg.len());
    assert!(
        data.imagery_attribution.as_deref().is_some_and(|s| s.contains("BD ORTHO")),
        "attribution BD ORTHO attendue: {:?}",
        data.imagery_attribution
    );
    assert!(data.features.as_ref().is_some_and(|f| f.len() > 20), "OSM trop pauvre");

    data.apply(&mut p);
    if let Ok(out) = std::env::var("SRW_DUMP_PROJECT") {
        p.save(&out, track_core::ProjectFormat::Binary).expect("sauvegarde projet live");
        println!("projet live écrit dans {out}");
    }

    fn scopeguard(path: &std::path::Path) -> impl Drop {
        struct Clean(PathBuf);
        impl Drop for Clean {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        Clean(path.to_owned())
    }
}
