<?php
/**
 * Removing the plugin in WordPress deletes everything it stored: its tables, its settings and the sync passwords (user meta).
 */
defined( 'WP_UNINSTALL_PLUGIN' ) || exit;
global $wpdb;
$wpdb->query( 'DROP TABLE IF EXISTS ' . $wpdb->prefix . 'mediaverse_podcasts_sync_devices' );
$wpdb->query( 'DROP TABLE IF EXISTS ' . $wpdb->prefix . 'mediaverse_podcasts_sync_data' );
delete_option( 'mediaverse_podcasts_sync' );
delete_option( 'mediaverse_podcasts_sync_db' );
delete_metadata( 'user', 0, 'mediaverse_podcasts_sync_auth', '', true );
delete_metadata( 'user', 0, 'mediaverse_podcasts_sync_pwver', '', true );
