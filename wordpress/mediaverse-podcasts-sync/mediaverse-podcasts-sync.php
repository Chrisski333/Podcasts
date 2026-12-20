<?php
/**
 * Plugin Name:       AUTEVICO Mediaverse Podcasts Sync
 * Description:       Synchronises podcast subscriptions, playback positions, saved episodes, "Up next" and playlists between the devices of each user (AUTEVICO Mediaverse Podcasts). End-to-end encrypted: WordPress only stores data it cannot read.
 * Version:           1.0.1
 * Plugin URI:        https://github.com/Chrisski333/Podcasts
 * Requires at least: 5.6
 * Requires PHP:      7.4
 * Author:            AUTEVICO
 * License:           GPL-3.0-only
 * License URI:       https://www.gnu.org/licenses/gpl-3.0.html
 * Text Domain:       mediaverse-podcasts-sync
 * Domain Path:       /languages
 *
 * Overview (details in the files of includes/):
 *   - Every WordPress user who may use the synchronisation (setting of the administrator: roles and/or single users) has exactly one
 *     synchronisation of their own: all devices of the user are synchronised with each other.
 *   - The user sets a sync password on the page "Synchronisation". The browser derives two keys from it (PBKDF2, see assets/admin.js):
 *     an authentication key, of which WordPress only stores a hash, and an encryption key that never leaves the devices. So the password
 *     itself never reaches WordPress, and WordPress cannot read the synchronised data (end-to-end encryption).
 *   - A device (the app) registers with the address, the user name and the password; it creates a key pair (Ed25519) and a registration
 *     code. The user enters the code on the page "Synchronisation"; only then is the device active. Every later request of the device is
 *     signed with its key; WordPress only knows the public key. Removing a device deletes its key and data - it has to register again.
 *   - A new password makes all devices enter it again (the data stored so far is deleted, it was encrypted with the old key).
 */

defined( 'ABSPATH' ) || exit;

define( 'MEDIAVERSE_PODCASTS_SYNC_VERSION', '1.0.1' );
define( 'MEDIAVERSE_PODCASTS_SYNC_FILE', __FILE__ );
define( 'MEDIAVERSE_PODCASTS_SYNC_DIR', plugin_dir_path( __FILE__ ) );

require_once MEDIAVERSE_PODCASTS_SYNC_DIR . 'includes/core.php';
require_once MEDIAVERSE_PODCASTS_SYNC_DIR . 'includes/rest.php';
require_once MEDIAVERSE_PODCASTS_SYNC_DIR . 'includes/admin.php';

register_activation_hook( __FILE__, 'mediaverse_podcasts_sync_install' );
add_action( 'plugins_loaded', 'mediaverse_podcasts_sync_load' );
add_action( 'rest_api_init', 'mediaverse_podcasts_sync_rest_routes' );
add_filter( 'rest_post_dispatch', 'mediaverse_podcasts_sync_rest_headers', 10, 3 );
if ( is_admin() ) {
	add_action( 'admin_menu', 'mediaverse_podcasts_sync_admin_menu' );
	add_action( 'admin_init', 'mediaverse_podcasts_sync_admin_actions' );
	add_filter( 'plugin_action_links_' . plugin_basename( __FILE__ ), 'mediaverse_podcasts_sync_action_links' );
}
