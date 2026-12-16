// SPDX-License-Identifier: GPL-2.0-only
/*
 * The RAM boot's init: brings up a CDC ACM gadget named for this build and
 * repeats `BEET_MARKER <marker>` on it once a second until power off, so a host
 * opening the port at any time reads the marker. The marker is BEET_BUILD from
 * /etc/beet-build. It mounts no storage and writes nothing outside /sys and
 * /dev.
 *
 * Built static against the image's glibc by post-image.sh.
 */
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <termios.h>
#include <unistd.h>

#define GADGET "/sys/kernel/config/usb_gadget/beet"
#define MARKER_MAX 64

static void log_line(const char *msg)
{
	int fd = open("/dev/kmsg", O_WRONLY | O_CLOEXEC);
	if (fd >= 0) {
		dprintf(fd, "beet-init: %s\n", msg);
		close(fd);
	}
}

static int write_file(const char *path, const char *value)
{
	int fd = open(path, O_WRONLY | O_CLOEXEC);
	if (fd < 0)
		return -1;
	ssize_t len = (ssize_t)strlen(value);
	int ok = write(fd, value, len) == len;
	close(fd);
	return ok ? 0 : -1;
}

/* the BEET_BUILD value from /etc/beet-build into marker */
static int read_marker(char *marker)
{
	char line[128];
	FILE *file = fopen("/etc/beet-build", "re");
	if (!file)
		return -1;
	int found = -1;
	while (fgets(line, sizeof(line), file)) {
		if (strncmp(line, "BEET_BUILD=", 11) != 0)
			continue;
		size_t len = strcspn(line + 11, "\r\n");
		if (len > 0 && len <= MARKER_MAX) {
			memcpy(marker, line + 11, len);
			marker[len] = '\0';
			found = 0;
		}
	}
	fclose(file);
	return found;
}

/* the first USB device controller's name into udc, waiting for its probe */
static int find_udc(char *udc, size_t size)
{
	for (int tries = 0; tries < 100; tries++) {
		DIR *dir = opendir("/sys/class/udc");
		if (dir) {
			struct dirent *entry;
			while ((entry = readdir(dir))) {
				if (entry->d_name[0] == '.')
					continue;
				snprintf(udc, size, "%s", entry->d_name);
				closedir(dir);
				return 0;
			}
			closedir(dir);
		}
		usleep(100 * 1000);
	}
	return -1;
}

/* the ACM gadget, 1209:0001 with product `beet-linux <marker>` and no serial number */
static int gadget_up(const char *marker)
{
	char product[96], udc[NAME_MAX + 1];
	snprintf(product, sizeof(product), "beet-linux %s", marker);
	if (mkdir(GADGET, 0755) || mkdir(GADGET "/strings/0x409", 0755) ||
	    mkdir(GADGET "/configs/c.1", 0755) ||
	    mkdir(GADGET "/configs/c.1/strings/0x409", 0755) ||
	    mkdir(GADGET "/functions/acm.usb0", 0755))
		return -1;
	if (write_file(GADGET "/idVendor", "0x1209") ||
	    write_file(GADGET "/idProduct", "0x0001") ||
	    write_file(GADGET "/bcdUSB", "0x0200") ||
	    write_file(GADGET "/strings/0x409/manufacturer", "Beet") ||
	    write_file(GADGET "/strings/0x409/product", product) ||
	    write_file(GADGET "/configs/c.1/strings/0x409/configuration", "acm") ||
	    write_file(GADGET "/configs/c.1/MaxPower", "100"))
		return -1;
	if (symlink(GADGET "/functions/acm.usb0", GADGET "/configs/c.1/acm.usb0"))
		return -1;
	if (find_udc(udc, sizeof(udc)))
		return -1;
	return write_file(GADGET "/UDC", udc);
}

/* the gadget's tty, raw so lines arrive as written */
static int open_console(void)
{
	int fd = open("/dev/ttyGS0", O_RDWR | O_NOCTTY | O_NONBLOCK | O_CLOEXEC);
	if (fd < 0)
		return -1;
	struct termios tio;
	if (tcgetattr(fd, &tio) == 0) {
		cfmakeraw(&tio);
		tcsetattr(fd, TCSANOW, &tio);
	}
	return fd;
}

int main(void)
{
	char marker[MARKER_MAX + 1] = "unknown";
	char line[96];

	// 1. the kernel's filesystems
	mount("devtmpfs", "/dev", "devtmpfs", MS_NOSUID, NULL);
	mount("proc", "/proc", "proc", MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL);
	mount("sysfs", "/sys", "sysfs", MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL);
	mount("configfs", "/sys/kernel/config", "configfs", MS_NOSUID | MS_NODEV | MS_NOEXEC, NULL);

	// 2. the build marker and the gadget it names
	if (read_marker(marker))
		log_line("no BEET_BUILD in /etc/beet-build");
	if (gadget_up(marker)) {
		snprintf(line, sizeof(line), "the ACM gadget failed: %s", strerror(errno));
		log_line(line);
	}

	// 3. the marker once a second, until power off, since PID 1 never exits
	snprintf(line, sizeof(line), "BEET_MARKER %s\r\n", marker);
	int fd = -1;
	for (;;) {
		if (fd < 0)
			fd = open_console();
		if (fd >= 0 && write(fd, line, strlen(line)) < 0 && errno != EAGAIN) {
			close(fd);
			fd = -1;
		}
		sleep(1);
	}
}
