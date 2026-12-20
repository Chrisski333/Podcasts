<?php
/**
 * Core of AUTEVICO Mediaverse Podcasts Sync: settings, database tables, translations and the rules who may synchronise.
 *
 * Tables:
 *   mediaverse_podcasts_sync_devices  the devices of the users: device id (32 hex characters, chosen by the app), name, system, app version,
 *                           public key (Ed25519, hex), state ('pending' = waiting for the registration code, 'active'), hash of the
 *                           registration code and its expiry time, the password version the device knows, times of registration and
 *                           of the last request, and the time stamp of its last signed request (protection against repeated requests)
 *   mediaverse_podcasts_sync_data     per user and device the encrypted data of the device (base64), its size, a tag (ETag) and the time it was written
 * User meta:
 *   mediaverse_podcasts_sync_auth     hash (wp_hash_password) of the authentication key derived from the sync password
 *   mediaverse_podcasts_sync_pwver    version of the password (raised with every new password)
 */

defined( 'ABSPATH' ) || exit;

// Number of PBKDF2 rounds for deriving the keys from the password - the app (src/wpsync.js) uses the same number
const MEDIAVERSE_PODCASTS_SYNC_ITERATIONS = 600000;
// Database schema version (raised when the tables change)
const MEDIAVERSE_PODCASTS_SYNC_DB = 1;
// Allowed intervals of the synchronisation in minutes and the default
const MEDIAVERSE_PODCASTS_SYNC_INTERVALS = array( 1, 2, 5, 10, 15, 30, 60 );
// Time a registration code is valid (seconds)
const MEDIAVERSE_PODCASTS_SYNC_CODE_TTL = 900;
// Failed attempts (password of a device, registration code) per user/address within 15 minutes before further attempts are refused
const MEDIAVERSE_PODCASTS_SYNC_MAX_FAILS = 10;

/** Names of the tables */
function mediaverse_podcasts_sync_table( $name ) {
	global $wpdb;
	return $wpdb->prefix . 'mediaverse_podcasts_sync_' . $name;
}

/** Settings of the plugin with their defaults */
function mediaverse_podcasts_sync_options() {
	$o = get_option( 'mediaverse_podcasts_sync', array() );
	return wp_parse_args( is_array( $o ) ? $o : array(), array(
		'slug'     => 'mediaverse-podcasts-sync', // first part of the address: <site>/wp-json/<slug>/v1
		'interval' => 5,                // minutes between two synchronisations of a device
		'max_mb'   => 5,                // largest data of one device in MB
		'roles'    => array( 'administrator' ),
		'users'    => array(),          // user ids allowed in addition to the roles
	) );
}

/** REST namespace (e.g. 'mediaverse-podcasts-sync/v1') and the full address of the synchronisation */
function mediaverse_podcasts_sync_namespace() {
	$o = mediaverse_podcasts_sync_options();
	return $o['slug'] . '/v1';
}
function mediaverse_podcasts_sync_address() {
	return untrailingslashit( rest_url( mediaverse_podcasts_sync_namespace() ) );
}

/** Creates or updates the tables (on activation and after an update of the plugin) */
function mediaverse_podcasts_sync_install() {
	global $wpdb;
	require_once ABSPATH . 'wp-admin/includes/upgrade.php';
	$c = $wpdb->get_charset_collate();
	dbDelta( 'CREATE TABLE ' . mediaverse_podcasts_sync_table( 'devices' ) . " (
  id bigint(20) unsigned NOT NULL AUTO_INCREMENT,
  user_id bigint(20) unsigned NOT NULL,
  device char(32) NOT NULL,
  name varchar(190) NOT NULL DEFAULT '',
  platform varchar(40) NOT NULL DEFAULT '',
  app varchar(60) NOT NULL DEFAULT '',
  pubkey char(64) NOT NULL DEFAULT '',
  state varchar(10) NOT NULL DEFAULT 'pending',
  code_hash char(64) NOT NULL DEFAULT '',
  expires bigint(20) NOT NULL DEFAULT 0,
  pw_version int(10) unsigned NOT NULL DEFAULT 0,
  created bigint(20) NOT NULL DEFAULT 0,
  last_seen bigint(20) NOT NULL DEFAULT 0,
  last_ts bigint(20) NOT NULL DEFAULT 0,
  PRIMARY KEY  (id),
  UNIQUE KEY user_device (user_id,device)
) $c;" );
	dbDelta( 'CREATE TABLE ' . mediaverse_podcasts_sync_table( 'data' ) . " (
  user_id bigint(20) unsigned NOT NULL,
  device char(32) NOT NULL,
  data longtext NOT NULL,
  size int(10) unsigned NOT NULL DEFAULT 0,
  etag char(40) NOT NULL DEFAULT '',
  updated bigint(20) NOT NULL DEFAULT 0,
  PRIMARY KEY  (user_id,device)
) $c;" );
	update_option( 'mediaverse_podcasts_sync_db', MEDIAVERSE_PODCASTS_SYNC_DB, false );
	if ( false === get_option( 'mediaverse_podcasts_sync' ) ) {
		add_option( 'mediaverse_podcasts_sync', mediaverse_podcasts_sync_options(), '', false );
	}
}

/** At every request: tables up to date (an update of the plugin does not run the activation hook) and translations loaded */
function mediaverse_podcasts_sync_load() {
	if ( (int) get_option( 'mediaverse_podcasts_sync_db' ) !== MEDIAVERSE_PODCASTS_SYNC_DB ) {
		mediaverse_podcasts_sync_install();
	}
	mediaverse_podcasts_sync_load_translations();
}

/**
 * Translations: the languages of the app - German, English, Czech, Welsh, Danish, French, Irish, Italian, Dutch, Norwegian, Polish,
 * Portuguese, Slovak, Swedish and Spanish. The file is chosen by the language of the locale, so regional variants (de_AT, de_CH, de_DE_formal, pt_BR, nn_NO, ...) get it too.
 */
function mediaverse_podcasts_sync_load_translations() {
	$locale = function_exists( 'determine_locale' ) ? determine_locale() : get_locale();
	$lang   = strtolower( substr( $locale, 0, 2 ) );
	$files  = array(
		'de' => 'de_DE', 'cs' => 'cs_CZ', 'cy' => 'cy', 'da' => 'da_DK', 'fr' => 'fr_FR', 'ga' => 'ga_IE', 'it' => 'it_IT', 'nl' => 'nl_NL',
		'nb' => 'nb_NO', 'nn' => 'nb_NO', 'no' => 'nb_NO', 'pl' => 'pl_PL', 'pt' => 'pt_PT', 'sk' => 'sk_SK', 'sv' => 'sv_SE', 'es' => 'es_ES',
	);
	if ( isset( $files[ $lang ] ) ) {
		load_textdomain( 'mediaverse-podcasts-sync', MEDIAVERSE_PODCASTS_SYNC_DIR . 'languages/mediaverse-podcasts-sync-' . $files[ $lang ] . '.mo' );
	}
}

/** May the user use the synchronisation? (one of the allowed roles, or chosen individually) */
function mediaverse_podcasts_sync_allowed( $user ) {
	if ( ! $user instanceof WP_User || ! $user->exists() ) {
		return false;
	}
	$o = mediaverse_podcasts_sync_options();
	if ( in_array( (int) $user->ID, array_map( 'intval', (array) $o['users'] ), true ) ) {
		return true;
	}
	return (bool) array_intersect( (array) $user->roles, (array) $o['roles'] );
}

/** Password version of a user (0 = no sync password set) */
function mediaverse_podcasts_sync_pwver( $user_id ) {
	return get_user_meta( $user_id, 'mediaverse_podcasts_sync_auth', true ) ? max( 1, (int) get_user_meta( $user_id, 'mediaverse_podcasts_sync_pwver', true ) ) : 0;
}

/**
 * Sets a new sync password (given as the authentication key the browser derived from it, 64 hex characters). The data stored so far is
 * deleted - it was encrypted with the old key; the devices stay registered but have to enter the new password.
 */
function mediaverse_podcasts_sync_set_password( $user_id, $auth ) {
	global $wpdb;
	update_user_meta( $user_id, 'mediaverse_podcasts_sync_auth', wp_hash_password( $auth ) );
	update_user_meta( $user_id, 'mediaverse_podcasts_sync_pwver', mediaverse_podcasts_sync_pwver( $user_id ) + 1 );
	$wpdb->delete( mediaverse_podcasts_sync_table( 'data' ), array( 'user_id' => $user_id ), array( '%d' ) );
}

/** Deletes everything of a user: devices, data and password (administrator, or the user's own "delete everything") */
function mediaverse_podcasts_sync_delete_user( $user_id ) {
	global $wpdb;
	$wpdb->delete( mediaverse_podcasts_sync_table( 'devices' ), array( 'user_id' => $user_id ), array( '%d' ) );
	$wpdb->delete( mediaverse_podcasts_sync_table( 'data' ), array( 'user_id' => $user_id ), array( '%d' ) );
	delete_user_meta( $user_id, 'mediaverse_podcasts_sync_auth' );
	delete_user_meta( $user_id, 'mediaverse_podcasts_sync_pwver' );
}
add_action( 'deleted_user', 'mediaverse_podcasts_sync_delete_user' );

/** Removes a device of a user together with its data */
function mediaverse_podcasts_sync_delete_device( $user_id, $device ) {
	global $wpdb;
	$wpdb->delete( mediaverse_podcasts_sync_table( 'devices' ), array( 'user_id' => $user_id, 'device' => $device ), array( '%d', '%s' ) );
	$wpdb->delete( mediaverse_podcasts_sync_table( 'data' ), array( 'user_id' => $user_id, 'device' => $device ), array( '%d', '%s' ) );
}

/** Devices of a user (pending registrations whose code expired are removed first) */
function mediaverse_podcasts_sync_devices( $user_id ) {
	global $wpdb;
	$t = mediaverse_podcasts_sync_table( 'devices' );
	$wpdb->query( $wpdb->prepare( "DELETE FROM $t WHERE user_id = %d AND state = 'pending' AND expires < %d", $user_id, time() ) );
	return $wpdb->get_results( $wpdb->prepare( "SELECT * FROM $t WHERE user_id = %d ORDER BY state, created", $user_id ) );
}

/**
 * Failed attempts: counted per key (user or address) for 15 minutes. mediaverse_podcasts_sync_blocked() tells whether too many attempts failed.
 */
function mediaverse_podcasts_sync_fail( $key ) {
	$k = 'mediaverse_podcasts_sync_fail_' . md5( $key );
	set_transient( $k, (int) get_transient( $k ) + 1, 15 * MINUTE_IN_SECONDS );
}
function mediaverse_podcasts_sync_blocked( $key ) {
	return (int) get_transient( 'mediaverse_podcasts_sync_fail_' . md5( $key ) ) >= MEDIAVERSE_PODCASTS_SYNC_MAX_FAILS;
}
function mediaverse_podcasts_sync_unfail( $key ) {
	delete_transient( 'mediaverse_podcasts_sync_fail_' . md5( $key ) );
}

/** Normalised registration code (letters and digits only, upper case) and its hash, as the app computes it */
function mediaverse_podcasts_sync_code_hash( $code ) {
	return hash( 'sha256', strtoupper( preg_replace( '/[^A-Za-z0-9]/', '', (string) $code ) ) );
}

/** Readable system name of a device */
function mediaverse_podcasts_sync_platform_name( $p ) {
	$names = array( 'darwin' => 'macOS', 'win32' => 'Windows', 'linux' => 'Linux', 'android' => 'Android', 'ios' => 'iOS' );
	return isset( $names[ $p ] ) ? $names[ $p ] : $p;
}
