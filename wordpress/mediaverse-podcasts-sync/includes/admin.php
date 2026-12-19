<?php
/**
 * Pages in WordPress:
 *   - Administrators: Settings -> Synchronisation. Their own synchronisation (if they may use it), then the settings of the plugin
 *     (address, interval, largest data per device, who may synchronise) and the list of the users who synchronise.
 *   - Other users who may synchronise: Profile -> Synchronisation, with their own synchronisation only.
 * Own synchronisation: the sync password (the browser derives the authentication key from it, see assets/admin.js - the password itself is
 * never sent), the field for the registration code of a new device, and the list of the devices with "Remove".
 * Every form carries a nonce and is checked for the rights of the user; after saving, the page is loaded again with a message (no form is
 * sent twice when reloading).
 */

defined( 'ABSPATH' ) || exit;

function mediaverse_podcasts_sync_admin_menu() {
	$title = __( 'Synchronisation', 'mediaverse-podcasts-sync' );
	if ( current_user_can( 'manage_options' ) ) {
		$hook = add_options_page( $title, $title, 'manage_options', 'mediaverse-podcasts-sync', 'mediaverse_podcasts_sync_page' );
	} elseif ( mediaverse_podcasts_sync_allowed( wp_get_current_user() ) ) {
		$hook = add_users_page( $title, $title, 'read', 'mediaverse-podcasts-sync', 'mediaverse_podcasts_sync_page' );
	} else {
		return;
	}
	add_action( 'admin_print_scripts-' . $hook, 'mediaverse_podcasts_sync_assets' );
}

function mediaverse_podcasts_sync_action_links( $links ) {
	array_unshift( $links, '<a href="' . esc_url( admin_url( 'options-general.php?page=mediaverse-podcasts-sync' ) ) . '">' . esc_html__( 'Settings', 'mediaverse-podcasts-sync' ) . '</a>' );
	return $links;
}

function mediaverse_podcasts_sync_assets() {
	$u = wp_get_current_user();
	wp_enqueue_style( 'mediaverse-podcasts-sync', plugins_url( 'assets/admin.css', MEDIAVERSE_PODCASTS_SYNC_FILE ), array(), MEDIAVERSE_PODCASTS_SYNC_VERSION );
	wp_enqueue_script( 'mediaverse-podcasts-sync', plugins_url( 'assets/admin.js', MEDIAVERSE_PODCASTS_SYNC_FILE ), array(), MEDIAVERSE_PODCASTS_SYNC_VERSION, true );
	wp_localize_script( 'mediaverse-podcasts-sync', 'mediaversePodcastsSync', array(
		'login'      => $u->user_login,
		'iterations' => MEDIAVERSE_PODCASTS_SYNC_ITERATIONS,
		'tooShort'   => __( 'The password must have at least 8 characters.', 'mediaverse-podcasts-sync' ),
		'mismatch'   => __( 'The two passwords are not the same.', 'mediaverse-podcasts-sync' ),
		'working'    => __( 'Deriving the keys …', 'mediaverse-podcasts-sync' ),
		'noCrypto'   => __( 'This browser cannot derive the keys here. The page must be opened over HTTPS.', 'mediaverse-podcasts-sync' ),
		'confirmNew' => __( 'All devices will have to enter the new password. Continue?', 'mediaverse-podcasts-sync' ),
		'copied'     => __( 'Copied', 'mediaverse-podcasts-sync' ),
	) );
}

/** URL of the page (the one the current user sees) */
function mediaverse_podcasts_sync_page_url( $args = array() ) {
	$base = current_user_can( 'manage_options' ) ? admin_url( 'options-general.php?page=mediaverse-podcasts-sync' ) : admin_url( 'users.php?page=mediaverse-podcasts-sync' );
	if ( ! current_user_can( 'manage_options' ) && ! current_user_can( 'list_users' ) ) {
		$base = admin_url( 'profile.php?page=mediaverse-podcasts-sync' );
	}
	return add_query_arg( $args, $base );
}

/** Handles the forms of the page (before any output), then loads the page again with a message */
function mediaverse_podcasts_sync_admin_actions() {
	if ( empty( $_POST['mediaverse_podcasts_sync_action'] ) ) {
		return;
	}
	$action = sanitize_key( wp_unslash( $_POST['mediaverse_podcasts_sync_action'] ) );
	check_admin_referer( 'mediaverse_podcasts_sync_' . $action );
	$user = wp_get_current_user();
	$msg  = '';
	$err  = '';
	switch ( $action ) {
		case 'password':
			if ( ! mediaverse_podcasts_sync_allowed( $user ) ) {
				wp_die( esc_html__( 'You may not use the synchronisation.', 'mediaverse-podcasts-sync' ) );
			}
			$auth = isset( $_POST['auth'] ) ? strtolower( sanitize_text_field( wp_unslash( $_POST['auth'] ) ) ) : '';
			if ( ! preg_match( '/^[0-9a-f]{64}$/', $auth ) ) {
				$err = 'nojs';
				break;
			}
			$first = ! mediaverse_podcasts_sync_pwver( $user->ID );
			mediaverse_podcasts_sync_set_password( $user->ID, $auth );
			$msg = $first ? 'pw_set' : 'pw_changed';
			break;
		case 'code':
			if ( ! mediaverse_podcasts_sync_allowed( $user ) ) {
				wp_die( esc_html__( 'You may not use the synchronisation.', 'mediaverse-podcasts-sync' ) );
			}
			$key = 'code:' . $user->ID;
			if ( mediaverse_podcasts_sync_blocked( $key ) ) {
				$err = 'blocked';
				break;
			}
			global $wpdb;
			$t    = mediaverse_podcasts_sync_table( 'devices' );
			$code = isset( $_POST['code'] ) ? sanitize_text_field( wp_unslash( $_POST['code'] ) ) : '';
			$row  = $wpdb->get_row( $wpdb->prepare( "SELECT id, name FROM $t WHERE user_id = %d AND state = 'pending' AND code_hash = %s AND expires >= %d", $user->ID, mediaverse_podcasts_sync_code_hash( $code ), time() ) );
			if ( ! $row ) {
				mediaverse_podcasts_sync_fail( $key );
				$err = 'code';
				break;
			}
			mediaverse_podcasts_sync_unfail( $key );
			$wpdb->update( $t, array( 'state' => 'active', 'code_hash' => '', 'expires' => 0 ), array( 'id' => $row->id ), array( '%s', '%s', '%d' ), array( '%d' ) );
			$msg = 'registered';
			break;
		case 'remove':
			$device = isset( $_POST['device'] ) ? sanitize_key( wp_unslash( $_POST['device'] ) ) : '';
			$owner  = isset( $_POST['user'] ) ? (int) $_POST['user'] : $user->ID;
			if ( $owner !== $user->ID && ! current_user_can( 'manage_options' ) ) {
				wp_die( esc_html__( 'You may not do this.', 'mediaverse-podcasts-sync' ) );
			}
			mediaverse_podcasts_sync_delete_device( $owner, $device );
			$msg = 'removed';
			break;
		case 'delete_all':
			mediaverse_podcasts_sync_delete_user( $user->ID );
			$msg = 'deleted';
			break;
		case 'settings':
			if ( ! current_user_can( 'manage_options' ) ) {
				wp_die( esc_html__( 'You may not do this.', 'mediaverse-podcasts-sync' ) );
			}
			$o    = mediaverse_podcasts_sync_options();
			$slug = isset( $_POST['slug'] ) ? sanitize_title( wp_unslash( $_POST['slug'] ) ) : $o['slug'];
			if ( ! preg_match( '/^[a-z0-9][a-z0-9-]{1,38}[a-z0-9]$/', $slug ) || in_array( $slug, array( 'wp', 'oembed', 'wp-site-health', 'wp-block-editor' ), true ) ) {
				$err  = 'slug';
				$slug = $o['slug'];
			}
			$interval = isset( $_POST['interval'] ) ? (int) $_POST['interval'] : 5;
			$max      = isset( $_POST['max_mb'] ) ? (int) $_POST['max_mb'] : 5;
			$roles    = isset( $_POST['roles'] ) ? array_map( 'sanitize_key', (array) wp_unslash( $_POST['roles'] ) ) : array();
			$users    = isset( $_POST['users'] ) ? array_map( 'intval', (array) wp_unslash( $_POST['users'] ) ) : array();
			update_option( 'mediaverse_podcasts_sync', array(
				'slug'     => $slug,
				'interval' => in_array( $interval, MEDIAVERSE_PODCASTS_SYNC_INTERVALS, true ) ? $interval : 5,
				'max_mb'   => in_array( $max, array( 1, 2, 5, 10, 20 ), true ) ? $max : 5,
				'roles'    => array_values( array_intersect( $roles, array_keys( wp_roles()->get_names() ) ) ),
				'users'    => array_values( array_filter( $users ) ),
			) );
			$msg = $err ? '' : 'saved';
			break;
		case 'delete_user':
			if ( ! current_user_can( 'manage_options' ) ) {
				wp_die( esc_html__( 'You may not do this.', 'mediaverse-podcasts-sync' ) );
			}
			mediaverse_podcasts_sync_delete_user( isset( $_POST['user'] ) ? (int) $_POST['user'] : 0 );
			$msg = 'user_deleted';
			break;
	}
	wp_safe_redirect( mediaverse_podcasts_sync_page_url( array_filter( array( 'cs_msg' => $msg, 'cs_err' => $err ) ) ) );
	exit;
}

/** Hidden fields of a form: action and nonce */
function mediaverse_podcasts_sync_form_fields( $action ) {
	echo '<input type="hidden" name="mediaverse_podcasts_sync_action" value="' . esc_attr( $action ) . '">';
	wp_nonce_field( 'mediaverse_podcasts_sync_' . $action );
}

/** Date and time in the format of the site ('–' for never) */
function mediaverse_podcasts_sync_when( $ts ) {
	return $ts ? esc_html( wp_date( get_option( 'date_format' ) . ' ' . get_option( 'time_format' ), (int) $ts ) ) : '–';
}

function mediaverse_podcasts_sync_page() {
	$user    = wp_get_current_user();
	$allowed = mediaverse_podcasts_sync_allowed( $user );
	$msgs    = array(
		'pw_set'       => __( 'The sync password is set. You can now register your devices.', 'mediaverse-podcasts-sync' ),
		'pw_changed'   => __( 'The sync password was changed. Every device asks for the new password; the data stored so far was deleted and is sent again by the devices.', 'mediaverse-podcasts-sync' ),
		'registered'   => __( 'The device is registered and synchronises from now on.', 'mediaverse-podcasts-sync' ),
		'removed'      => __( 'The device was removed. It no longer synchronises; to synchronise it again, register it anew.', 'mediaverse-podcasts-sync' ),
		'deleted'      => __( 'Your synchronisation was deleted: devices, data and password.', 'mediaverse-podcasts-sync' ),
		'saved'        => __( 'Settings saved.', 'mediaverse-podcasts-sync' ),
		'user_deleted' => __( 'The synchronisation of the user was deleted.', 'mediaverse-podcasts-sync' ),
	);
	$errs = array(
		'code'    => __( 'This code is not valid. Check it, or create a new one in the app (a code is valid for 15 minutes).', 'mediaverse-podcasts-sync' ),
		'blocked' => __( 'Too many wrong attempts. Please wait 15 minutes.', 'mediaverse-podcasts-sync' ),
		'nojs'    => __( 'The password could not be processed. JavaScript must be on and the page must be opened over HTTPS.', 'mediaverse-podcasts-sync' ),
		'slug'    => __( 'The address part may only contain lower case letters, digits and hyphens (3 to 40 characters). The other settings were saved.', 'mediaverse-podcasts-sync' ),
	);
	$msg = isset( $_GET['cs_msg'] ) ? sanitize_key( $_GET['cs_msg'] ) : '';
	$err = isset( $_GET['cs_err'] ) ? sanitize_key( $_GET['cs_err'] ) : '';
	// Heading with the app icon of AUTEVICO Mediaverse Podcasts (assets/icon.svg); the picture is decorative, the heading names the page
	echo '<div class="wrap mediaverse-podcasts-sync"><h1 class="cs-title"><img class="cs-logo" src="' . esc_url( plugins_url( 'assets/icon.svg', MEDIAVERSE_PODCASTS_SYNC_FILE ) ) . '" alt="" width="36" height="36"> ' . esc_html__( 'Synchronisation', 'mediaverse-podcasts-sync' ) . '</h1>';
	if ( isset( $msgs[ $msg ] ) ) {
		echo '<div class="notice notice-success is-dismissible"><p>' . esc_html( $msgs[ $msg ] ) . '</p></div>';
	}
	if ( isset( $errs[ $err ] ) ) {
		echo '<div class="notice notice-error"><p>' . esc_html( $errs[ $err ] ) . '</p></div>';
	}
	echo '<p class="cs-intro">' . esc_html__( 'AUTEVICO Mediaverse Podcasts Sync keeps your podcast app the same on all your devices: subscriptions, playback positions, played and saved episodes, "Up next" and playlists. The data is encrypted on your devices with your sync password - this website cannot read it.', 'mediaverse-podcasts-sync' ) . '</p>';
	if ( $allowed ) {
		mediaverse_podcasts_sync_own_section( $user );
	} else {
		echo '<div class="notice notice-info inline"><p>' . esc_html__( 'Your account may not use the synchronisation. You can change this below under "Who may synchronise".', 'mediaverse-podcasts-sync' ) . '</p></div>';
	}
	if ( current_user_can( 'manage_options' ) ) {
		mediaverse_podcasts_sync_settings_section();
		mediaverse_podcasts_sync_users_section();
	}
	echo '</div>';
}

/** Own synchronisation: address and user name for the app, password, registration code, devices */
function mediaverse_podcasts_sync_own_section( $user ) {
	$has_pw = mediaverse_podcasts_sync_pwver( $user->ID ) > 0;
	echo '<h2>' . esc_html__( 'Your synchronisation', 'mediaverse-podcasts-sync' ) . '</h2>';
	echo '<table class="form-table" role="presentation"><tbody>';
	echo '<tr><th scope="row">' . esc_html__( 'Sync address', 'mediaverse-podcasts-sync' ) . '</th><td><code class="cs-copy" id="cs-address">' . esc_html( mediaverse_podcasts_sync_address() ) . '</code> <button type="button" class="button button-small cs-copy-btn" data-copy="cs-address">' . esc_html__( 'Copy', 'mediaverse-podcasts-sync' ) . '</button>';
	echo '<p class="description">' . esc_html__( 'Enter this address, your user name and your sync password in the app (Settings → Sync → WordPress).', 'mediaverse-podcasts-sync' ) . '</p></td></tr>';
	echo '<tr><th scope="row">' . esc_html__( 'User name', 'mediaverse-podcasts-sync' ) . '</th><td><code>' . esc_html( $user->user_login ) . '</code></td></tr>';
	echo '</tbody></table>';

	// Password: the fields have no name - only the derived authentication key (hidden field 'auth') is sent
	echo '<h3>' . esc_html( $has_pw ? __( 'Change sync password', 'mediaverse-podcasts-sync' ) : __( 'Set sync password', 'mediaverse-podcasts-sync' ) ) . '</h3>';
	echo '<p class="description">' . esc_html__( 'Use a password of its own for the synchronisation, not your WordPress password. It encrypts your data: without it, nobody can read the data - not even this website. If you forget it, set a new one; your devices then send their data again.', 'mediaverse-podcasts-sync' ) . '</p>';
	echo '<form method="post" id="cs-pw-form" data-change="' . ( $has_pw ? '1' : '' ) . '">';
	mediaverse_podcasts_sync_form_fields( 'password' );
	echo '<input type="hidden" name="auth" value="">';
	echo '<table class="form-table" role="presentation"><tbody>';
	echo '<tr><th scope="row"><label for="cs-pass">' . esc_html__( 'Password', 'mediaverse-podcasts-sync' ) . '</label></th><td><input type="password" id="cs-pass" class="regular-text" autocomplete="new-password" minlength="8" required></td></tr>';
	echo '<tr><th scope="row"><label for="cs-pass2">' . esc_html__( 'Repeat password', 'mediaverse-podcasts-sync' ) . '</label></th><td><input type="password" id="cs-pass2" class="regular-text" autocomplete="new-password" minlength="8" required>';
	echo '<p class="cs-pw-msg" aria-live="polite"></p></td></tr>';
	echo '</tbody></table>';
	submit_button( $has_pw ? __( 'Change password', 'mediaverse-podcasts-sync' ) : __( 'Set password', 'mediaverse-podcasts-sync' ), 'primary', 'submit', false );
	echo '</form>';

	if ( ! $has_pw ) {
		return;
	}
	// Registration code of a new device
	echo '<h3>' . esc_html__( 'Register a device', 'mediaverse-podcasts-sync' ) . '</h3>';
	echo '<p class="description">' . esc_html__( 'After you entered the address, user name and password in the app, it shows a registration code. Enter it here - only then does the device synchronise.', 'mediaverse-podcasts-sync' ) . '</p>';
	echo '<form method="post" class="cs-code-form">';
	mediaverse_podcasts_sync_form_fields( 'code' );
	echo '<input type="text" name="code" class="cs-code" placeholder="XXXX-XXXX" maxlength="12" autocomplete="off" spellcheck="false" required> ';
	submit_button( __( 'Register', 'mediaverse-podcasts-sync' ), 'secondary', 'submit', false );
	echo '</form>';

	// Devices
	echo '<h3>' . esc_html__( 'Registered devices', 'mediaverse-podcasts-sync' ) . '</h3>';
	mediaverse_podcasts_sync_device_table( $user->ID );

	echo '<details class="cs-danger"><summary>' . esc_html__( 'Delete synchronisation', 'mediaverse-podcasts-sync' ) . '</summary>';
	echo '<p>' . esc_html__( 'Deletes all devices, the stored data and the sync password. The data on your devices stays.', 'mediaverse-podcasts-sync' ) . '</p>';
	echo '<form method="post" onsubmit="return confirm(this.dataset.q)" data-q="' . esc_attr__( 'Really delete the synchronisation?', 'mediaverse-podcasts-sync' ) . '">';
	mediaverse_podcasts_sync_form_fields( 'delete_all' );
	submit_button( __( 'Delete everything', 'mediaverse-podcasts-sync' ), 'delete', 'submit', false );
	echo '</form></details>';
}

/** Table of the devices of a user, each with "Remove" */
function mediaverse_podcasts_sync_device_table( $user_id ) {
	global $wpdb;
	$devices = mediaverse_podcasts_sync_devices( $user_id );
	if ( ! $devices ) {
		echo '<p>' . esc_html__( 'No device is registered yet.', 'mediaverse-podcasts-sync' ) . '</p>';
		return;
	}
	$pwver = mediaverse_podcasts_sync_pwver( $user_id );
	$sizes = array();
	foreach ( $wpdb->get_results( $wpdb->prepare( 'SELECT device, size, updated FROM ' . mediaverse_podcasts_sync_table( 'data' ) . ' WHERE user_id = %d', $user_id ) ) as $x ) {
		$sizes[ $x->device ] = $x;
	}
	echo '<table class="widefat striped cs-devices"><thead><tr><th>' . esc_html__( 'Device', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'System', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'State', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'Registered', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'Last synchronisation', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'Data', 'mediaverse-podcasts-sync' ) . '</th><th></th></tr></thead><tbody>';
	foreach ( $devices as $d ) {
		if ( 'pending' === $d->state ) {
			$state = __( 'Waiting for the registration code', 'mediaverse-podcasts-sync' );
		} elseif ( (int) $d->pw_version !== $pwver ) {
			$state = __( 'Waiting for the new password', 'mediaverse-podcasts-sync' );
		} else {
			$state = __( 'Active', 'mediaverse-podcasts-sync' );
		}
		$x = isset( $sizes[ $d->device ] ) ? $sizes[ $d->device ] : null;
		echo '<tr><td><strong>' . esc_html( $d->name ? $d->name : $d->device ) . '</strong>' . ( $d->app ? '<br><span class="description">' . esc_html( $d->app ) . '</span>' : '' ) . '</td>';
		echo '<td>' . esc_html( mediaverse_podcasts_sync_platform_name( $d->platform ) ) . '</td><td>' . esc_html( $state ) . '</td>';
		echo '<td>' . mediaverse_podcasts_sync_when( $d->created ) . '</td><td>' . mediaverse_podcasts_sync_when( $d->last_seen ) . '</td>';
		echo '<td>' . ( $x ? esc_html( size_format( $x->size, 1 ) ) : '–' ) . '</td><td>';
		echo '<form method="post" onsubmit="return confirm(this.dataset.q)" data-q="' . esc_attr__( 'Remove this device? It will no longer synchronise until it is registered again.', 'mediaverse-podcasts-sync' ) . '">';
		mediaverse_podcasts_sync_form_fields( 'remove' );
		echo '<input type="hidden" name="device" value="' . esc_attr( $d->device ) . '"><input type="hidden" name="user" value="' . esc_attr( $user_id ) . '">';
		submit_button( __( 'Remove', 'mediaverse-podcasts-sync' ), 'link-delete small', 'submit', false );
		echo '</form></td></tr>';
	}
	echo '</tbody></table>';
}

/** Settings of the plugin (administrators) */
function mediaverse_podcasts_sync_settings_section() {
	$o = mediaverse_podcasts_sync_options();
	echo '<hr><h2>' . esc_html__( 'Settings', 'mediaverse-podcasts-sync' ) . '</h2><form method="post">';
	mediaverse_podcasts_sync_form_fields( 'settings' );
	echo '<table class="form-table" role="presentation"><tbody>';
	echo '<tr><th scope="row"><label for="cs-slug">' . esc_html__( 'Address', 'mediaverse-podcasts-sync' ) . '</label></th><td><code>' . esc_html( untrailingslashit( rest_url() ) ) . '/</code><input type="text" id="cs-slug" name="slug" value="' . esc_attr( $o['slug'] ) . '" class="regular-text cs-slug"><code>/v1</code>';
	echo '<p class="description">' . esc_html__( 'Address the apps use. If you change it, every device has to be set up with the new address.', 'mediaverse-podcasts-sync' ) . '</p></td></tr>';
	echo '<tr><th scope="row"><label for="cs-interval">' . esc_html__( 'Interval', 'mediaverse-podcasts-sync' ) . '</label></th><td><select id="cs-interval" name="interval">';
	foreach ( MEDIAVERSE_PODCASTS_SYNC_INTERVALS as $m ) {
		/* translators: %d: number of minutes */
		echo '<option value="' . esc_attr( $m ) . '"' . selected( (int) $o['interval'], $m, false ) . '>' . esc_html( sprintf( _n( 'every minute', 'every %d minutes', $m, 'mediaverse-podcasts-sync' ), $m ) ) . '</option>';
	}
	echo '</select><p class="description">' . esc_html__( 'How often each device looks for changes of the other devices and sends its own. A longer interval lowers the load of the server; changes then take longer to arrive.', 'mediaverse-podcasts-sync' ) . '</p></td></tr>';
	echo '<tr><th scope="row"><label for="cs-max">' . esc_html__( 'Largest data per device', 'mediaverse-podcasts-sync' ) . '</label></th><td><select id="cs-max" name="max_mb">';
	foreach ( array( 1, 2, 5, 10, 20 ) as $m ) {
		echo '<option value="' . esc_attr( $m ) . '"' . selected( (int) $o['max_mb'], $m, false ) . '>' . esc_html( $m . ' MB' ) . '</option>';
	}
	echo '</select><p class="description">' . esc_html__( 'The data of one device is usually far below 1 MB, even with many podcasts.', 'mediaverse-podcasts-sync' ) . '</p></td></tr>';
	echo '<tr><th scope="row">' . esc_html__( 'Who may synchronise', 'mediaverse-podcasts-sync' ) . '</th><td><fieldset><legend class="screen-reader-text">' . esc_html__( 'Roles', 'mediaverse-podcasts-sync' ) . '</legend>';
	echo '<p class="description">' . esc_html__( 'Users with one of these roles:', 'mediaverse-podcasts-sync' ) . '</p>';
	foreach ( wp_roles()->get_names() as $key => $name ) {
		echo '<label class="cs-role"><input type="checkbox" name="roles[]" value="' . esc_attr( $key ) . '"' . checked( in_array( $key, (array) $o['roles'], true ), true, false ) . '> ' . esc_html( translate_user_role( $name ) ) . '</label>';
	}
	echo '</fieldset><p class="description">' . esc_html__( 'and in addition these users:', 'mediaverse-podcasts-sync' ) . '</p><select name="users[]" multiple size="6" class="cs-users">';
	foreach ( get_users( array( 'fields' => array( 'ID', 'user_login', 'display_name' ), 'number' => 1000, 'orderby' => 'login' ) ) as $u ) {
		echo '<option value="' . esc_attr( $u->ID ) . '"' . selected( in_array( (int) $u->ID, array_map( 'intval', (array) $o['users'] ), true ), true, false ) . '>' . esc_html( $u->display_name . ' (' . $u->user_login . ')' ) . '</option>';
	}
	echo '</select><p class="description">' . esc_html__( 'Hold Ctrl (Cmd on a Mac) to choose several users. Users who may no longer synchronise keep their data until you delete it below; their devices stop synchronising.', 'mediaverse-podcasts-sync' ) . '</p></td></tr>';
	echo '</tbody></table>';
	submit_button();
	echo '</form>';
}

/** Users who use the synchronisation (administrators): devices, data, last synchronisation, delete */
function mediaverse_podcasts_sync_users_section() {
	global $wpdb;
	$t   = mediaverse_podcasts_sync_table( 'devices' );
	$d   = mediaverse_podcasts_sync_table( 'data' );
	$ids = array_unique( array_merge(
		array_map( 'intval', $wpdb->get_col( "SELECT DISTINCT user_id FROM $t" ) ),
		array_map( 'intval', $wpdb->get_col( $wpdb->prepare( "SELECT user_id FROM $wpdb->usermeta WHERE meta_key = %s", 'mediaverse_podcasts_sync_auth' ) ) )
	) );
	echo '<hr><h2>' . esc_html__( 'Users who synchronise', 'mediaverse-podcasts-sync' ) . '</h2>';
	if ( ! $ids ) {
		echo '<p>' . esc_html__( 'Nobody uses the synchronisation yet.', 'mediaverse-podcasts-sync' ) . '</p>';
		return;
	}
	echo '<table class="widefat striped"><thead><tr><th>' . esc_html__( 'User', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'Devices', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'Data', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'Last synchronisation', 'mediaverse-podcasts-sync' ) . '</th><th>' . esc_html__( 'Allowed', 'mediaverse-podcasts-sync' ) . '</th><th></th></tr></thead><tbody>';
	foreach ( $ids as $id ) {
		$u = get_userdata( $id );
		if ( ! $u ) {
			continue;
		}
		$n    = (int) $wpdb->get_var( $wpdb->prepare( "SELECT COUNT(*) FROM $t WHERE user_id = %d AND state = 'active'", $id ) );
		$size = (int) $wpdb->get_var( $wpdb->prepare( "SELECT COALESCE(SUM(size), 0) FROM $d WHERE user_id = %d", $id ) );
		$last = (int) $wpdb->get_var( $wpdb->prepare( "SELECT MAX(last_seen) FROM $t WHERE user_id = %d", $id ) );
		echo '<tr><td>' . esc_html( $u->display_name . ' (' . $u->user_login . ')' ) . '</td><td>' . esc_html( number_format_i18n( $n ) ) . '</td><td>' . esc_html( size_format( $size, 1 ) ) . '</td><td>' . mediaverse_podcasts_sync_when( $last ) . '</td>';
		echo '<td>' . esc_html( mediaverse_podcasts_sync_allowed( $u ) ? __( 'Yes', 'mediaverse-podcasts-sync' ) : __( 'No', 'mediaverse-podcasts-sync' ) ) . '</td><td>';
		echo '<form method="post" onsubmit="return confirm(this.dataset.q)" data-q="' . esc_attr__( 'Delete the synchronisation of this user (devices, data and password)?', 'mediaverse-podcasts-sync' ) . '">';
		mediaverse_podcasts_sync_form_fields( 'delete_user' );
		echo '<input type="hidden" name="user" value="' . esc_attr( $id ) . '">';
		submit_button( __( 'Delete', 'mediaverse-podcasts-sync' ), 'link-delete small', 'submit', false );
		echo '</form></td></tr>';
	}
	echo '</tbody></table>';
}
