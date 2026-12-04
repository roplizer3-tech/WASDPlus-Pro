package com.wasdplus.companion;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.os.Bundle;
import android.view.Gravity;
import android.widget.LinearLayout;
import android.widget.TextView;

public final class MainActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        layout.setGravity(Gravity.CENTER);
        layout.setBackgroundColor(Color.parseColor("#080B11"));
        layout.setPadding(48, 48, 48, 48);

        TextView title = new TextView(this);
        title.setText("WASD+ Pro Companion");
        title.setTextColor(Color.parseColor("#00E5FF"));
        title.setTextSize(22f);
        title.setGravity(Gravity.CENTER);
        layout.addView(title);

        TextView sub = new TextView(this);
        boolean micOk = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED;
        sub.setText(micOk
            ? "Connected Helper Ready (RECORD_AUDIO granted)"
            : "Waiting for RECORD_AUDIO permission...");
        sub.setTextColor(Color.parseColor("#CBD5E1"));
        sub.setTextSize(14f);
        sub.setGravity(Gravity.CENTER);
        sub.setPadding(0, 24, 0, 0);
        layout.addView(sub);

        setContentView(layout);

        if (!micOk) {
            requestPermissions(new String[]{Manifest.permission.RECORD_AUDIO}, 101);
        }
    }
}
