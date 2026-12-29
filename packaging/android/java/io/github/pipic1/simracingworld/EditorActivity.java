package io.github.pipic1.simracingworld;

import android.app.NativeActivity;
import android.os.Bundle;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;

/** Charge libeditor_app.so (voir le manifeste) et extrait les exemples embarqués. */
public class EditorActivity extends NativeActivity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        copyExamples();
        super.onCreate(savedInstanceState);
    }

    private void copyExamples() {
        File dir = new File(getFilesDir(), "examples");
        if (!dir.isDirectory() && !dir.mkdirs()) {
            return;
        }
        String[] names;
        try {
            names = getAssets().list("examples");
        } catch (IOException e) {
            return;
        }
        if (names == null) {
            return;
        }
        byte[] buf = new byte[16384];
        for (String name : names) {
            File dst = new File(dir, name);
            if (dst.isFile() && dst.length() > 0) {
                continue;
            }
            try (InputStream in = getAssets().open("examples/" + name);
                 FileOutputStream out = new FileOutputStream(dst)) {
                int n;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                }
            } catch (IOException ignored) {
                dst.delete();
            }
        }
    }
}
