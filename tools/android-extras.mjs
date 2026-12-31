// Adds the native Android part (src-tauri/android, see src-tauri/src/mobile.rs) to the Android project that 'tauri android init'
// generates in src-tauri/gen/android (that project is not part of the repository). Run by .github/workflows/android.yml after the init:
//
//   node tools/android-extras.mjs
//
// It
// - copies the Kotlin sources and resources into app/src/main,
// - adds to the manifest (since 3.5.5 also picture in picture for the main activity): the permissions for the foreground service (media playback), wake/Wi-Fi locks and multicast (Chromecast
//   search); the playback service (media browser for Android Auto), the receiver of the widget and of the notification buttons, and the
//   Android Auto declaration,
// - adds the AndroidX media library (media session, media style notification, media browser) to the app's build.gradle.kts.
// Every step checks whether it was done already, so running it twice does no harm.
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const src = path.join(root, 'src-tauri/android/src/main');
const app = path.join(root, 'src-tauri/gen/android/app');
const main = path.join(app, 'src/main');
if (!fs.existsSync(main)) { console.error('Android project not found - run "tauri android init" first'); process.exit(1); }

// 1. Sources and resources
fs.cpSync(src, main, { recursive: true });
console.log('copied', src, '->', main);

// 2. Manifest
const mfPath = path.join(main, 'AndroidManifest.xml');
let mf = fs.readFileSync(mfPath, 'utf8');
const perms = [
  'android.permission.FOREGROUND_SERVICE',
  'android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK',
  'android.permission.WAKE_LOCK',
  'android.permission.ACCESS_WIFI_STATE',
  'android.permission.CHANGE_WIFI_MULTICAST_STATE',
  'android.permission.POST_NOTIFICATIONS',
];
for (const p of perms) {
  if (!mf.includes(`"${p}"`)) mf = mf.replace(/<application/, `<uses-permission android:name="${p}" />\n    <application`);
}
const components = `
        <!-- Playback service: foreground service while an episode plays, media session, notification, Android Auto (PlaybackService.kt) -->
        <service android:name=".PlaybackService" android:exported="true" android:foregroundServiceType="mediaPlayback">
            <intent-filter>
                <action android:name="android.media.browse.MediaBrowserService" />
            </intent-filter>
        </service>
        <!-- Home screen widget; also receives the buttons of the notification (PlayerWidget.kt) -->
        <receiver android:name=".PlayerWidget" android:exported="false" android:label="Podcasts">
            <intent-filter>
                <action android:name="android.appwidget.action.APPWIDGET_UPDATE" />
            </intent-filter>
            <meta-data android:name="android.appwidget.provider" android:resource="@xml/player_widget_info" />
        </receiver>
        <!-- Android Auto: the program offers media -->
        <meta-data android:name="com.google.android.gms.car.application" android:resource="@xml/automotive_app_desc" />
    </application>`;
if (!mf.includes('.PlaybackService')) {
  const i = mf.lastIndexOf('</application>');
  if (i < 0) { console.error('no </application> in the manifest'); process.exit(1); }
  mf = mf.slice(0, i) + components.trimStart() + mf.slice(i + '</application>'.length);
}
// (since 3.5.5) picture in picture for video podcasts: the main activity may become a small window (see MediaPlugin.pip)
if (!mf.includes('supportsPictureInPicture')) {
  mf = mf.replace(/<activity(?![^>]*supportsPictureInPicture)/, '<activity android:supportsPictureInPicture="true"');
}
fs.writeFileSync(mfPath, mf);
console.log('manifest updated');

// 3. Gradle dependency
const gPath = path.join(app, 'build.gradle.kts');
let g = fs.readFileSync(gPath, 'utf8');
if (!g.includes('androidx.media:media')) {
  if (!/dependencies\s*\{/.test(g)) { console.error('no dependencies block in build.gradle.kts'); process.exit(1); }
  g = g.replace(/dependencies\s*\{/, 'dependencies {\n    // media session, media style notification and media browser (see src-tauri/android)\n    implementation("androidx.media:media:1.7.0")');
  fs.writeFileSync(gPath, g);
}
console.log('build.gradle.kts updated');
