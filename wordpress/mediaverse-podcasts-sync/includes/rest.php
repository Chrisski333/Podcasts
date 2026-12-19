<?php
/**
 * Interface for the app (REST, namespace '<slug>/v1', see mediaverse_podcasts_sync_namespace):
 *
 *   GET    /config        (open)      { app: 'mediaverse-podcasts-sync', version, interval, iterations } - lets the app check the address
 *   POST   /register      (password)  { user, auth, device, name, platform, app, pubkey, code } -> { state: 'pending', expires }
 *                                     user = user name or e-mail address, auth = authentication key (64 hex characters, derived from the
 *                                     sync password), pubkey = public Ed25519 key of the device (64 hex characters), code = SHA-256 of the
 *                                     registration code the app shows. The device waits until the user enters the code in WordPress.
 *   GET    /status        (signed)    { state: 'active' | 'pending' | 'password', interval }
 *   GET    /files         (signed)    { interval, files: [{ device, name, platform, app, updated, size, etag }] } - the other devices
 *   GET    /file/<device> (signed)    { device, etag, data } - encrypted data of one device of the same user (base64)
 *   PUT    /file          (signed)    { data } -> { etag } - stores the encrypted data of this device
 *   POST   /repass        (signed)    { auth } - the device knows the new password (after the user changed it)
 *   DELETE /device        (signed)    the device leaves the synchronisation (switched off in the app)
 *
 * Signed requests carry the headers X-Podcasts-User (user name), X-Podcasts-Device (device id), X-Podcasts-Time (milliseconds) and
 * X-Podcasts-Signature: the Ed25519 signature (base64) of "METHOD\nROUTE\nUSER\nDEVICE\nTIME\nSHA-256 OF THE BODY (hex)", ROUTE being
 * the path after the namespace (e.g. '/files'). The time must be within 10 minutes of the server's time and later than the one of the
 * device's previous request, so a recorded request cannot be sent again. Errors: { code, message } with the HTTP status (codes:
 * invalid_login, no_password, forbidden, blocked, unknown_device, pending, password, bad_signature, too_large, bad_request).
 */

defined( 'ABSPATH' ) || exit;

function mediaverse_podcasts_sync_rest_routes() {
	$ns = mediaverse_podcasts_sync_namespace();
	$open = array( 'permission_callback' => '__return_true' );
	register_rest_route( $ns, '/config', $open + array( 'methods' => 'GET', 'callback' => 'mediaverse_podcasts_sync_rest_config' ) );
	register_rest_route( $ns, '/register', $open + array( 'methods' => 'POST', 'callback' => 'mediaverse_podcasts_sync_rest_register' ) );
	$signed = array( 'permission_callback' => 'mediaverse_podcasts_sync_rest_verify' );
	register_rest_route( $ns, '/status', $signed + array( 'methods' => 'GET', 'callback' => 'mediaverse_podcasts_sync_rest_status' ) );
	register_rest_route( $ns, '/files', $signed + array( 'methods' => 'GET', 'callback' => 'mediaverse_podcasts_sync_rest_files' ) );
	register_rest_route( $ns, '/file/(?P<device>[0-9a-f]{32})', $signed + array( 'methods' => 'GET', 'callback' => 'mediaverse_podcasts_sync_rest_file_get' ) );
	register_rest_route( $ns, '/file', $signed + array( 'methods' => 'PUT', 'callback' => 'mediaverse_podcasts_sync_rest_file_put' ) );
	register_rest_route( $ns, '/repass', $signed + array( 'methods' => 'POST', 'callback' => 'mediaverse_podcasts_sync_rest_repass' ) );
	register_rest_route( $ns, '/device', $signed + array( 'methods' => 'DELETE', 'callback' => 'mediaverse_podcasts_sync_rest_leave' ) );
}

/** The user and the device of the current signed request (set by mediaverse_podcasts_sync_rest_verify, read by the handlers) */
function mediaverse_podcasts_sync_ctx( $set = null ) {
	static $ctx = null;
	if ( null !== $set ) {
		$ctx = $set;
	}
	return $ctx;
}

/** Error answer */
function mediaverse_podcasts_sync_error( $code, $status, $message = '' ) {
	return new WP_Error( $code, $message ? $message : $code, array( 'status' => $status ) );
}

/** Answers of the interface are never cached (caching plugins, proxies, CDNs) */
function mediaverse_podcasts_sync_rest_headers( $response, $server, $request ) {
	if ( 0 === strpos( ltrim( $request->get_route(), '/' ), mediaverse_podcasts_sync_namespace() ) && $response instanceof WP_REST_Response ) {
		$response->header( 'Cache-Control', 'no-store, private, max-age=0' );
		$response->header( 'X-Robots-Tag', 'noindex' );
	}
	return $response;
}

/** Interval of the synchronisation in minutes */
function mediaverse_podcasts_sync_interval() {
	$o = mediaverse_podcasts_sync_options();
	return in_array( (int) $o['interval'], MEDIAVERSE_PODCASTS_SYNC_INTERVALS, true ) ? (int) $o['interval'] : 5;
}

function mediaverse_podcasts_sync_rest_config() {
	return array( 'app' => 'mediaverse-podcasts-sync', 'version' => MEDIAVERSE_PODCASTS_SYNC_VERSION, 'interval' => mediaverse_podcasts_sync_interval(), 'iterations' => MEDIAVERSE_PODCASTS_SYNC_ITERATIONS );
}

/** Address of the client (for counting failed attempts) */
function mediaverse_podcasts_sync_client_ip() {
	return isset( $_SERVER['REMOTE_ADDR'] ) ? sanitize_text_field( wp_unslash( $_SERVER['REMOTE_ADDR'] ) ) : '';
}

/**
 * Registration of a device: checks the user and the password (as authentication key), then notes the device as 'pending' with the hash of
 * its registration code. The same device registering again replaces its earlier registration (new key) - it is inactive until the new code
 * is entered. Unknown user and wrong password give the same answer, so that the interface does not reveal which users exist.
 */
function mediaverse_podcasts_sync_rest_register( WP_REST_Request $r ) {
	global $wpdb;
	$ip = 'ip:' . mediaverse_podcasts_sync_client_ip();
	if ( mediaverse_podcasts_sync_blocked( $ip ) ) {
		return mediaverse_podcasts_sync_error( 'blocked', 429 );
	}
	$p      = (array) $r->get_json_params();
	$login  = isset( $p['user'] ) ? trim( (string) $p['user'] ) : '';
	$auth   = isset( $p['auth'] ) ? strtolower( (string) $p['auth'] ) : '';
	$device = isset( $p['device'] ) ? (string) $p['device'] : '';
	$pub    = isset( $p['pubkey'] ) ? strtolower( (string) $p['pubkey'] ) : '';
	$code   = isset( $p['code'] ) ? strtolower( (string) $p['code'] ) : '';
	if ( '' === $login || ! preg_match( '/^[0-9a-f]{64}$/', $auth ) || ! preg_match( '/^[0-9a-f]{32}$/', $device )
		|| ! preg_match( '/^[0-9a-f]{64}$/', $pub ) || ! preg_match( '/^[0-9a-f]{64}$/', $code ) ) {
		return mediaverse_podcasts_sync_error( 'bad_request', 400 );
	}
	$user = get_user_by( 'login', $login );
	if ( ! $user && is_email( $login ) ) {
		$user = get_user_by( 'email', $login );
	}
	$ukey = $user ? 'user:' . $user->ID : '';
	if ( $user && mediaverse_podcasts_sync_blocked( $ukey ) ) {
		return mediaverse_podcasts_sync_error( 'blocked', 429 );
	}
	$hash = $user ? get_user_meta( $user->ID, 'mediaverse_podcasts_sync_auth', true ) : '';
	if ( ! $user || ( $hash && ! wp_check_password( $auth, $hash, $user->ID ) ) ) {
		mediaverse_podcasts_sync_fail( $ip );
		if ( $user ) {
			mediaverse_podcasts_sync_fail( $ukey );
		}
		return mediaverse_podcasts_sync_error( 'invalid_login', 401 );
	}
	if ( ! mediaverse_podcasts_sync_allowed( $user ) ) {
		return mediaverse_podcasts_sync_error( 'forbidden', 403 );
	}
	if ( ! $hash ) {
		return mediaverse_podcasts_sync_error( 'no_password', 409 );
	}
	mediaverse_podcasts_sync_unfail( $ukey );
	$t       = mediaverse_podcasts_sync_table( 'devices' );
	$pending = (int) $wpdb->get_var( $wpdb->prepare( "SELECT COUNT(*) FROM $t WHERE user_id = %d AND state = 'pending' AND expires >= %d AND device <> %s", $user->ID, time(), $device ) );
	if ( $pending >= 5 ) {
		return mediaverse_podcasts_sync_error( 'blocked', 429 );
	}
	$expires = time() + MEDIAVERSE_PODCASTS_SYNC_CODE_TTL;
	$row     = array(
		'user_id'    => $user->ID,
		'device'     => $device,
		'name'       => mb_substr( sanitize_text_field( isset( $p['name'] ) ? (string) $p['name'] : '' ), 0, 190 ),
		'platform'   => mb_substr( sanitize_key( isset( $p['platform'] ) ? (string) $p['platform'] : '' ), 0, 40 ),
		'app'        => mb_substr( sanitize_text_field( isset( $p['app'] ) ? (string) $p['app'] : '' ), 0, 60 ),
		'pubkey'     => $pub,
		'state'      => 'pending',
		'code_hash'  => $code,
		'expires'    => $expires,
		'pw_version' => mediaverse_podcasts_sync_pwver( $user->ID ),
		'created'    => time(),
		'last_seen'  => 0,
		'last_ts'    => 0,
	);
	mediaverse_podcasts_sync_delete_device( $user->ID, $device );
	$wpdb->insert( $t, $row );
	return array( 'state' => 'pending', 'expires' => $expires, 'user' => $user->user_login );
}

/**
 * Checks a signed request (permission_callback): the device must exist and the signature, the time and the user must be right. The
 * device found is kept in mediaverse_podcasts_sync_ctx() (row and user) for the handlers. Pending devices may only ask for their state; devices that
 * do not know the current password may only ask for their state and send the new password.
 */
function mediaverse_podcasts_sync_rest_verify( WP_REST_Request $r ) {
	global $wpdb;
	$login  = (string) $r->get_header( 'x_podcasts_user' );
	$device = (string) $r->get_header( 'x_podcasts_device' );
	$time   = (string) $r->get_header( 'x_podcasts_time' );
	$sig    = base64_decode( (string) $r->get_header( 'x_podcasts_signature' ), true );
	if ( '' === $login || ! preg_match( '/^[0-9a-f]{32}$/', $device ) || ! preg_match( '/^\d{10,16}$/', $time ) || ! $sig || 64 !== strlen( $sig ) ) {
		return mediaverse_podcasts_sync_error( 'bad_signature', 401 );
	}
	$user = get_user_by( 'login', $login );
	if ( ! $user ) {
		return mediaverse_podcasts_sync_error( 'unknown_device', 401 );
	}
	$t   = mediaverse_podcasts_sync_table( 'devices' );
	$row = $wpdb->get_row( $wpdb->prepare( "SELECT * FROM $t WHERE user_id = %d AND device = %s", $user->ID, $device ) );
	if ( ! $row || ( 'pending' === $row->state && (int) $row->expires < time() ) ) {
		return mediaverse_podcasts_sync_error( 'unknown_device', 401 );
	}
	$route   = substr( $r->get_route(), strlen( '/' . mediaverse_podcasts_sync_namespace() ) );
	$message = $r->get_method() . "\n" . $route . "\n" . $login . "\n" . $device . "\n" . $time . "\n" . hash( 'sha256', (string) $r->get_body() );
	try {
		$ok = sodium_crypto_sign_verify_detached( $sig, $message, hex2bin( $row->pubkey ) );
	} catch ( Exception $e ) {
		$ok = false;
	}
	if ( ! $ok ) {
		return mediaverse_podcasts_sync_error( 'bad_signature', 401 );
	}
	$ms  = (int) $time;
	$now = (int) round( microtime( true ) * 1000 );
	if ( abs( $now - $ms ) > 600000 || $ms <= (int) $row->last_ts ) {
		return mediaverse_podcasts_sync_error( 'bad_signature', 401, 'time' );
	}
	$wpdb->update( $t, array( 'last_ts' => $ms, 'last_seen' => time() ), array( 'id' => $row->id ), array( '%d', '%d' ), array( '%d' ) );
	if ( ! mediaverse_podcasts_sync_allowed( $user ) ) {
		return mediaverse_podcasts_sync_error( 'forbidden', 403 );
	}
	$route_name = preg_replace( '#^/file/.*#', '/file', $route );
	if ( 'pending' === $row->state && '/status' !== $route_name && '/device' !== $route_name ) {
		return mediaverse_podcasts_sync_error( 'pending', 409 );
	}
	if ( (int) $row->pw_version !== mediaverse_podcasts_sync_pwver( $user->ID ) && ! in_array( $route_name, array( '/status', '/repass', '/device' ), true ) ) {
		return mediaverse_podcasts_sync_error( 'password', 409 );
	}
	mediaverse_podcasts_sync_ctx( array( 'user' => $user, 'row' => $row ) );
	return true;
}

function mediaverse_podcasts_sync_rest_status( WP_REST_Request $r ) {
	$row   = mediaverse_podcasts_sync_ctx()['row'];
	$state = 'pending' === $row->state ? 'pending' : ( (int) $row->pw_version !== mediaverse_podcasts_sync_pwver( mediaverse_podcasts_sync_ctx()['user']->ID ) ? 'password' : 'active' );
	return array( 'state' => $state, 'interval' => mediaverse_podcasts_sync_interval(), 'expires' => 'pending' === $row->state ? (int) $row->expires : 0 );
}

function mediaverse_podcasts_sync_rest_files( WP_REST_Request $r ) {
	global $wpdb;
	$uid = mediaverse_podcasts_sync_ctx()['user']->ID;
	$d   = mediaverse_podcasts_sync_table( 'data' );
	$t   = mediaverse_podcasts_sync_table( 'devices' );
	$rows = $wpdb->get_results( $wpdb->prepare(
		"SELECT x.device, x.size, x.etag, x.updated, v.name, v.platform, v.app FROM $d x JOIN $t v ON v.user_id = x.user_id AND v.device = x.device
		 WHERE x.user_id = %d AND v.state = 'active' AND x.device <> %s ORDER BY x.updated DESC",
		$uid,
		mediaverse_podcasts_sync_ctx()['row']->device
	) );
	$files = array();
	foreach ( $rows as $x ) {
		$files[] = array( 'device' => $x->device, 'name' => $x->name, 'platform' => $x->platform, 'app' => $x->app, 'updated' => (int) $x->updated, 'size' => (int) $x->size, 'etag' => $x->etag );
	}
	return array( 'interval' => mediaverse_podcasts_sync_interval(), 'files' => $files );
}

function mediaverse_podcasts_sync_rest_file_get( WP_REST_Request $r ) {
	global $wpdb;
	$d   = mediaverse_podcasts_sync_table( 'data' );
	$t   = mediaverse_podcasts_sync_table( 'devices' );
	$row = $wpdb->get_row( $wpdb->prepare(
		"SELECT x.device, x.etag, x.data FROM $d x JOIN $t v ON v.user_id = x.user_id AND v.device = x.device WHERE x.user_id = %d AND x.device = %s AND v.state = 'active'",
		mediaverse_podcasts_sync_ctx()['user']->ID,
		$r['device']
	) );
	if ( ! $row ) {
		return mediaverse_podcasts_sync_error( 'not_found', 404 );
	}
	return array( 'device' => $row->device, 'etag' => $row->etag, 'data' => $row->data );
}

function mediaverse_podcasts_sync_rest_file_put( WP_REST_Request $r ) {
	global $wpdb;
	$p    = (array) $r->get_json_params();
	$data = isset( $p['data'] ) ? (string) $p['data'] : '';
	if ( '' === $data || ! preg_match( '/^[A-Za-z0-9+\/]+={0,2}$/', $data ) ) {
		return mediaverse_podcasts_sync_error( 'bad_request', 400 );
	}
	$o    = mediaverse_podcasts_sync_options();
	$size = (int) floor( strlen( $data ) * 3 / 4 );
	if ( $size > max( 1, (int) $o['max_mb'] ) * 1048576 ) {
		return mediaverse_podcasts_sync_error( 'too_large', 413 );
	}
	$etag = sha1( $data );
	$wpdb->replace( mediaverse_podcasts_sync_table( 'data' ), array(
		'user_id' => mediaverse_podcasts_sync_ctx()['user']->ID,
		'device'  => mediaverse_podcasts_sync_ctx()['row']->device,
		'data'    => $data,
		'size'    => $size,
		'etag'    => $etag,
		'updated' => time(),
	), array( '%d', '%s', '%s', '%d', '%s', '%d' ) );
	return array( 'etag' => $etag, 'interval' => mediaverse_podcasts_sync_interval() );
}

/** The device sends the authentication key of the new password; with the right one it may synchronise again */
function mediaverse_podcasts_sync_rest_repass( WP_REST_Request $r ) {
	global $wpdb;
	$user = mediaverse_podcasts_sync_ctx()['user'];
	$key  = 'user:' . $user->ID;
	if ( mediaverse_podcasts_sync_blocked( $key ) ) {
		return mediaverse_podcasts_sync_error( 'blocked', 429 );
	}
	$p    = (array) $r->get_json_params();
	$auth = isset( $p['auth'] ) ? strtolower( (string) $p['auth'] ) : '';
	$hash = get_user_meta( $user->ID, 'mediaverse_podcasts_sync_auth', true );
	if ( ! $hash || ! preg_match( '/^[0-9a-f]{64}$/', $auth ) || ! wp_check_password( $auth, $hash, $user->ID ) ) {
		mediaverse_podcasts_sync_fail( $key );
		return mediaverse_podcasts_sync_error( 'invalid_login', 401 );
	}
	mediaverse_podcasts_sync_unfail( $key );
	$wpdb->update( mediaverse_podcasts_sync_table( 'devices' ), array( 'pw_version' => mediaverse_podcasts_sync_pwver( $user->ID ) ), array( 'id' => mediaverse_podcasts_sync_ctx()['row']->id ), array( '%d' ), array( '%d' ) );
	return array( 'state' => 'active', 'interval' => mediaverse_podcasts_sync_interval() );
}

function mediaverse_podcasts_sync_rest_leave( WP_REST_Request $r ) {
	mediaverse_podcasts_sync_delete_device( mediaverse_podcasts_sync_ctx()['user']->ID, mediaverse_podcasts_sync_ctx()['row']->device );
	return array( 'state' => 'removed' );
}
