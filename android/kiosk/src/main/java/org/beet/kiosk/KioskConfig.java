package org.beet.kiosk;

import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.regex.Pattern;

/**
 * What the kiosk shows and how it reaches it: the page, the proxy and the
 * proxy's credential. Provisioning sends them as the launching intent's
 * extras, and the kiosk keeps the last complete set in its private
 * preferences, so a launch as HOME, which carries none, shows the same page.
 * Nothing here is built into the APK.
 */
final class KioskConfig {
	static final String URL = "url";
	static final String PROXY_HOST = "proxy_host";
	static final String PROXY_PORT = "proxy_port";
	static final String PROXY_USERNAME = "proxy_username";
	static final String PROXY_PASSWORD = "proxy_password";

	private static final String PREFS = "kiosk";
	private static final Pattern IPV4 =
		Pattern.compile("^(25[0-5]|2[0-4]\\d|1?\\d?\\d)(\\.(25[0-5]|2[0-4]\\d|1?\\d?\\d)){3}$");

	final String url;
	final String proxyHost;
	final int proxyPort;
	final String proxyUsername;
	final String proxyPassword;

	private KioskConfig(String url, String proxyHost, int proxyPort, String proxyUsername, String proxyPassword) {
		this.url = url;
		this.proxyHost = proxyHost;
		this.proxyPort = proxyPort;
		this.proxyUsername = proxyUsername;
		this.proxyPassword = proxyPassword;
	}

	/**
	 * The intent's set if it carries a valid one, which then replaces the
	 * kept set, else the kept set, else null.
	 */
	static KioskConfig update(Context context, Intent intent) {
		SharedPreferences prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE);
		KioskConfig sent = intent == null ? null : fromIntent(intent);
		if (sent != null) {
			prefs.edit()
				.putString(URL, sent.url)
				.putString(PROXY_HOST, sent.proxyHost)
				.putInt(PROXY_PORT, sent.proxyPort)
				.putString(PROXY_USERNAME, sent.proxyUsername)
				.putString(PROXY_PASSWORD, sent.proxyPassword)
				.commit();
			return sent;
		}
		return validated(
			prefs.getString(URL, null),
			prefs.getString(PROXY_HOST, null),
			prefs.getInt(PROXY_PORT, 0),
			prefs.getString(PROXY_USERNAME, null),
			prefs.getString(PROXY_PASSWORD, null));
	}

	/** Whether the two reach the page by the same proxy and credential. */
	boolean sameProxy(KioskConfig other) {
		return other != null
			&& proxyHost.equals(other.proxyHost)
			&& proxyPort == other.proxyPort
			&& proxyUsername.equals(other.proxyUsername)
			&& proxyPassword.equals(other.proxyPassword);
	}

	/**
	 * Writes the Gecko prefs file the runtime reads at start: every request
	 * through the proxy, named by an IP literal since the frame resolves no
	 * names, and every service that would resolve or call out on its own
	 * turned off.
	 */
	File writeGeckoConfig(Context context) throws IOException {
		File file = new File(context.getFilesDir(), "geckoview-config.yaml");
		String yaml = "prefs:\n"
			+ "  network.proxy.type: 1\n"
			+ "  network.proxy.http: \"" + proxyHost + "\"\n"
			+ "  network.proxy.http_port: " + proxyPort + "\n"
			+ "  network.proxy.ssl: \"" + proxyHost + "\"\n"
			+ "  network.proxy.ssl_port: " + proxyPort + "\n"
			+ "  network.proxy.no_proxies_on: \"\"\n"
			+ "  network.connectivity-service.enabled: false\n"
			+ "  network.captive-portal-service.enabled: false\n"
			+ "  network.dns.disablePrefetch: true\n"
			+ "  network.prefetch-next: false\n"
			+ "  browser.safebrowsing.malware.enabled: false\n"
			+ "  browser.safebrowsing.phishing.enabled: false\n"
			+ "  browser.safebrowsing.downloads.enabled: false\n"
			+ "  browser.safebrowsing.blockedURIs.enabled: false\n"
			// with lookups off, the lists they fetch are only traffic
			+ "  browser.safebrowsing.provider.google4.updateURL: \"\"\n"
			+ "  browser.safebrowsing.provider.google4.gethashURL: \"\"\n"
			+ "  browser.safebrowsing.provider.google.updateURL: \"\"\n"
			+ "  browser.safebrowsing.provider.google.gethashURL: \"\"\n"
			+ "  browser.safebrowsing.provider.mozilla.updateURL: \"\"\n"
			+ "  browser.safebrowsing.provider.mozilla.gethashURL: \"\"\n"
			+ "  media.peerconnection.enabled: false\n"
			+ "  dom.ipc.processCount: 1\n";
		try (FileOutputStream out = new FileOutputStream(file)) {
			out.write(yaml.getBytes(StandardCharsets.UTF_8));
		}
		return file;
	}

	private static KioskConfig fromIntent(Intent intent) {
		String port = intent.getStringExtra(PROXY_PORT);
		int parsed;
		try {
			parsed = port == null ? 0 : Integer.parseInt(port);
		} catch (NumberFormatException err) {
			parsed = 0;
		}
		return validated(
			intent.getStringExtra(URL),
			intent.getStringExtra(PROXY_HOST),
			parsed,
			intent.getStringExtra(PROXY_USERNAME),
			intent.getStringExtra(PROXY_PASSWORD));
	}

	/** A complete set: an https page, an IPv4 proxy and a credential. */
	private static KioskConfig validated(String url, String host, int port, String username, String password) {
		boolean valid = url != null && url.startsWith("https://")
			&& host != null && IPV4.matcher(host).matches()
			&& port > 0 && port < 65536
			&& username != null && !username.isEmpty()
			&& password != null && !password.isEmpty();
		return valid ? new KioskConfig(url, host, port, username, password) : null;
	}
}
