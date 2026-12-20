=== AUTEVICO Mediaverse Podcasts Sync ===
Tags: podcast, sync, synchronisation, mediaverse, encryption
Requires at least: 5.6
Tested up to: 7.2
Requires PHP: 7.4
Stable tag: 1.0.1
License: GPLv3
License URI: https://www.gnu.org/licenses/gpl-3.0.html

Your own WordPress website as the sync server of the podcast app AUTEVICO Mediaverse Podcasts - end-to-end encrypted, one synchronisation
per user.

== Description ==

AUTEVICO Mediaverse Podcasts Sync keeps AUTEVICO Mediaverse Podcasts the same on all devices of a user: subscriptions, playback
positions, played and saved episodes, "Up next", playlists and (optionally) the settings.

* Each WordPress user has their own synchronisation; all their devices are synchronised alike.
* End-to-end encrypted: the app encrypts the data with a key derived from the sync password (PBKDF2, AES-256-GCM). The website stores
  data it cannot read, and only a hash of a value derived from the password.
* No access without registration: after address, user name and sync password are entered in the app, it shows a registration code that
  has to be entered on the page "Synchronisation" in WordPress. Every device signs its requests with its own key (Ed25519).
* The page lists the registered devices; a removed device has to be registered again.
* Changing the sync password: every device asks for the new password.
* Settings (administrators): the address of the interface, the interval (to lower the load of the server), the largest data per device,
  and who may synchronise - by role (default: administrators) and/or single users.
* Languages: English, German, Czech, Welsh, Danish, French, Irish, Italian, Dutch, Norwegian, Polish, Portuguese, Slovak, Swedish, Spanish.

== Installation ==

1. Plugins → Add New → Upload Plugin, choose mediaverse-podcasts-sync.zip (from the release of AUTEVICO Mediaverse Podcasts), activate.
2. Settings → Synchronisation: set the sync password (HTTPS is required for the page to derive the keys).
3. In AUTEVICO Mediaverse Podcasts: Settings → Sync → WordPress: enter the address shown on the page, the user name and the sync
   password, then enter the registration code the app shows on the page in WordPress.

== Changelog ==

= 1.0.1 =
* Translations into Czech, Welsh, Polish and Slovak.
* New icon of AUTEVICO Mediaverse Podcasts on the settings page.

= 1.0.0 =
* First version.
