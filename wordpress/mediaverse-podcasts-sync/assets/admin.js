/*
 * AUTEVICO Mediaverse Podcasts Sync - page "Synchronisation".
 * Sync password: the browser derives the keys from the password the same way as the app (src-tauri/src/wpsync.rs of AUTEVICO Mediaverse Podcasts):
 *   master = PBKDF2-SHA256(password, 'mediaverse-podcasts-sync:v1:' + user name in lower case, iterations, 32 bytes)
 *   auth   = HMAC-SHA256(master, 'auth')  -> sent to WordPress, which stores only a hash of it
 *   enc    = HMAC-SHA256(master, 'enc')   -> encrypts the data; never computed here and never sent
 * The password fields have no name, so the password itself is never sent.
 * Registration code: typed in upper case with a hyphen after four characters. "Copy" copies the sync address.
 */
(function () {
	'use strict';
	var C = window.mediaversePodcastsSync || {};
	var hex = function (buf) { return Array.prototype.map.call(new Uint8Array(buf), function (b) { return ('0' + b.toString(16)).slice(-2); }).join(''); };

	async function authKey(password, login) {
		var enc = new TextEncoder();
		var base = await crypto.subtle.importKey('raw', enc.encode(password.normalize('NFC')), 'PBKDF2', false, ['deriveBits']);
		var master = await crypto.subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt: enc.encode('mediaverse-podcasts-sync:v1:' + login.trim().toLowerCase()), iterations: C.iterations }, base, 256);
		var hk = await crypto.subtle.importKey('raw', master, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
		return hex(await crypto.subtle.sign('HMAC', hk, enc.encode('auth')));
	}

	var form = document.getElementById('cs-pw-form');
	if (form) {
		var msg = form.querySelector('.cs-pw-msg');
		form.addEventListener('submit', function (ev) {
			ev.preventDefault();
			var p1 = document.getElementById('cs-pass'), p2 = document.getElementById('cs-pass2');
			msg.classList.add('cs-err');
			if (p1.value.length < 8) { msg.textContent = C.tooShort; return; }
			if (p1.value !== p2.value) { msg.textContent = C.mismatch; return; }
			if (!window.crypto || !crypto.subtle || !window.isSecureContext) { msg.textContent = C.noCrypto; return; }
			if (form.dataset.change && !window.confirm(C.confirmNew)) return;
			msg.classList.remove('cs-err'); msg.textContent = C.working;
			var btn = form.querySelector('[type=submit]'); btn.disabled = true;
			authKey(p1.value, C.login).then(function (a) {
				form.elements.auth.value = a;
				p1.value = ''; p2.value = '';
				HTMLFormElement.prototype.submit.call(form);
			}).catch(function () { msg.classList.add('cs-err'); msg.textContent = C.noCrypto; btn.disabled = false; });
		});
	}

	document.querySelectorAll('.cs-code').forEach(function (inp) {
		inp.addEventListener('input', function () {
			var v = inp.value.toUpperCase().replace(/[^A-Z0-9]/g, '').slice(0, 8);
			inp.value = v.length > 4 ? v.slice(0, 4) + '-' + v.slice(4) : v;
		});
	});

	document.querySelectorAll('.cs-copy-btn').forEach(function (b) {
		b.addEventListener('click', function () {
			var text = document.getElementById(b.dataset.copy).textContent, label = b.textContent;
			var done = function () { b.textContent = C.copied; setTimeout(function () { b.textContent = label; }, 1500); };
			if (navigator.clipboard) navigator.clipboard.writeText(text).then(done);
		});
	});
})();
