# `gpu-probe`, which asks a GPU what it does, for a test image alone.
GPU_PROBE_VERSION = 1
GPU_PROBE_SITE = $(BR2_EXTERNAL_BEET_LINUX_PATH)/package/gpu-probe/src
GPU_PROBE_SITE_METHOD = local
GPU_PROBE_DEPENDENCIES = host-pkgconf libdrm libegl libgbm libgles vulkan-loader
define GPU_PROBE_BUILD_CMDS
	$(TARGET_CC) $(TARGET_CFLAGS) $(TARGET_LDFLAGS) -Wall -o $(@D)/gpu-probe $(@D)/gpu-probe.c \
		`$(PKG_CONFIG_HOST_BINARY) --cflags --libs libdrm egl gbm glesv2 vulkan`
endef
define GPU_PROBE_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(@D)/gpu-probe $(TARGET_DIR)/usr/bin/gpu-probe
endef
$(eval $(generic-package))
