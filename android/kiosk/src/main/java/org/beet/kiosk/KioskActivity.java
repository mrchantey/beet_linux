package org.beet.kiosk;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.util.Log;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import java.io.File;
import java.io.IOException;
import org.mozilla.geckoview.ContentBlocking;
import org.mozilla.geckoview.GeckoResult;
import org.mozilla.geckoview.GeckoRuntime;
import org.mozilla.geckoview.GeckoRuntimeSettings;
import org.mozilla.geckoview.GeckoSession;
import org.mozilla.geckoview.GeckoSession.PromptDelegate.AuthPrompt;
import org.mozilla.geckoview.GeckoView;
import org.mozilla.geckoview.WebRequestError;

/**
 * The kiosk's one screen: GeckoView showing the configured page full screen,
 * HTTPS only, every request through the configured proxy, whose `407` it
 * answers with the configured credential once, never again after a refusal,
 * so a wrong credential never loops. It has no other UI.
 */
public final class KioskActivity extends Activity {
	private static final String TAG = "kiosk";

	/** Gecko's one runtime in this process, and the config it started with. */
	private static GeckoRuntime runtime;
	private static KioskConfig runtimeConfig;

	private GeckoSession session;

	@Override
	protected void onCreate(Bundle state) {
		super.onCreate(state);
		KioskConfig config = KioskConfig.update(this, getIntent());
		if (config == null) {
			Log.w(TAG, "no page configured: provision the kiosk with its url, proxy and credential");
			setContentView(new View(this));
			return;
		}
		GeckoView view = new GeckoView(this);
		setContentView(view);
		hideSystemBars();
		try {
			show(view, config);
		} catch (IOException err) {
			Log.e(TAG, "cannot write the Gecko config", err);
		}
	}

	@Override
	protected void onNewIntent(Intent intent) {
		super.onNewIntent(intent);
		KioskConfig config = KioskConfig.update(this, intent);
		if (config == null) return;
		if (!config.sameProxy(runtimeConfig)) {
			// the proxy is read once, at the runtime's start, so a new one
			// needs a new process; HOME relaunches it with the kept config
			Log.i(TAG, "proxy changed, restarting");
			finishAndRemoveTask();
			System.exit(0);
			return;
		}
		runtimeConfig = config;
		if (session != null) session.loadUri(config.url);
	}

	@Override
	protected void onDestroy() {
		if (session != null) session.close();
		super.onDestroy();
	}

	private void show(GeckoView view, KioskConfig config) throws IOException {
		if (runtime == null) {
			File prefs = config.writeGeckoConfig(this);
			runtime = GeckoRuntime.create(this, new GeckoRuntimeSettings.Builder()
				.configFilePath(prefs.getAbsolutePath())
				.allowInsecureConnections(GeckoRuntimeSettings.HTTPS_ONLY)
				.trustedRecursiveResolverMode(GeckoRuntimeSettings.TRR_MODE_DISABLED)
				.fissionEnabled(false)
				.extensionsProcessEnabled(false)
				// no Safe Browsing lookups and no provider, so no list is
				// fetched from Google: GeckoView's own defaults name both its
				// v4 and v5 providers, over the config file's prefs
				.contentBlocking(new ContentBlocking.Settings.Builder()
					.safeBrowsing(ContentBlocking.SafeBrowsing.NONE)
					.safeBrowsingProviders()
					.build())
				.build());
		}
		runtimeConfig = config;
		session = new GeckoSession();
		session.setPromptDelegate(new ProxyAuth());
		session.setNavigationDelegate(new LoadErrors());
		session.setProgressDelegate(new LoadOutcomes());
		session.open(runtime);
		view.setSession(session);
		Log.i(TAG, "loading the configured page");
		session.loadUri(config.url);
	}

	private void hideSystemBars() {
		WindowInsetsController controller = getWindow().getInsetsController();
		if (controller == null) return;
		controller.hide(WindowInsets.Type.systemBars());
		controller.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
	}

	/**
	 * Logs why a load failed, by WebRequestError's category and code, ie a
	 * certificate the frame's clock dates as not yet valid, and shows
	 * nothing in its place.
	 */
	private static final class LoadErrors implements GeckoSession.NavigationDelegate {
		@Override
		public GeckoResult<String> onLoadError(GeckoSession session, String uri, WebRequestError error) {
			Log.w(TAG, "load failed: category " + error.category + ", code " + error.code);
			return null;
		}
	}

	/** Logs each page load's outcome. */
	private static final class LoadOutcomes implements GeckoSession.ProgressDelegate {
		@Override
		public void onPageStop(GeckoSession session, boolean success) {
			Log.i(TAG, success ? "page loaded" : "page did not load");
		}
	}

	/** Answers the proxy's challenge, and only the proxy's. */
	private static final class ProxyAuth implements GeckoSession.PromptDelegate {
		@Override
		public GeckoResult<PromptResponse> onAuthPrompt(GeckoSession session, AuthPrompt prompt) {
			int flags = prompt.authOptions.flags;
			boolean proxy = (flags & AuthPrompt.AuthOptions.Flags.PROXY) != 0;
			boolean failed = (flags & AuthPrompt.AuthOptions.Flags.PREVIOUS_FAILED) != 0;
			KioskConfig config = runtimeConfig;
			if (!proxy || failed || config == null) {
				Log.w(TAG, proxy ? "proxy refused the credential, not retrying" : "dismissed a site's auth prompt");
				return GeckoResult.fromValue(prompt.dismiss());
			}
			Log.i(TAG, "answering the proxy's challenge");
			return GeckoResult.fromValue(prompt.confirm(config.proxyUsername, config.proxyPassword));
		}
	}
}
