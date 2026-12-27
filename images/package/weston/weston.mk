# weston-terminal alone, of the compositor Buildroot packages it in: an image's runtime is its
# Wayland server, so weston's own, its shells and its other tools stay out of the image.
define WESTON_KEEP_TERMINAL
	rm -f $(TARGET_DIR)/usr/bin/wcap-*
	find $(TARGET_DIR)/usr/bin -name 'weston*' ! -name weston-terminal -delete
	rm -rf $(TARGET_DIR)/usr/lib/weston $(TARGET_DIR)/usr/lib/libweston-* $(TARGET_DIR)/usr/libexec/weston-*
endef
WESTON_POST_INSTALL_TARGET_HOOKS += WESTON_KEEP_TERMINAL
