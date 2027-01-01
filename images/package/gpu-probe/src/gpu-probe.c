// Asks a GPU what it does, one part at a time so a driver that dies in one leaves the rest:
//
//   gpu-probe devices          each device under /dev/dri, its driver, and a VideoCore IV's identity
//   gpu-probe vulkan           the loader, its extensions, and a device made of each GPU it finds
//   gpu-probe gles <version>   an OpenGL ES context of that version, ie 3.0
//   gpu-probe limits           what an OpenGL ES 2.0 context allows, and the formats it draws to
//   gpu-probe draw             a triangle drawn off screen and read back, then timed at 1024x768
//
// Exit 1 where what was asked for is refused, the refusal printed.
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include <fcntl.h>
#include <gbm.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <vulkan/vulkan.h>
#include <xf86drm.h>

// the kernel's `drm_vc4_get_param`, of vc4_drm.h, which not every libdrm installs
struct vc4_param {
	__u32 param;
	__u32 pad;
	__u64 value;
};
#define VC4_GET_PARAM DRM_IOWR(DRM_COMMAND_BASE + 0x07, struct vc4_param)

static int devices(void) {
	int found = 0;
	for (int minor = 0; minor < 192; minor++) {
		char path[32];
		snprintf(path, sizeof path, "/dev/dri/%s%d", minor < 128 ? "card" : "renderD", minor);
		int device = open(path, O_RDWR | O_CLOEXEC);
		if (device < 0) continue;
		found++;
		drmVersionPtr version = drmGetVersion(device);
		if (version) {
			printf("%s: driver %s %d.%d.%d, %s\n", path, version->name, version->version_major,
				version->version_minor, version->version_patchlevel, version->desc);
			if (!strcmp(version->name, "vc4")) {
				static const char *names[] = {"ident0", "ident1", "ident2", "branches", "etc1", "threaded fs", "fixed rcl order", "madvise", "perfmon"};
				for (__u32 param = 0; param < 9; param++) {
					struct vc4_param asked = {.param = param};
					if (drmIoctl(device, VC4_GET_PARAM, &asked)) printf("  %s: refused, %m\n", names[param]);
					else printf("  %s: 0x%llx\n", names[param], (unsigned long long)asked.value);
				}
			}
			drmFreeVersion(version);
		}
		close(device);
	}
	if (!found) printf("no device under /dev/dri opens\n");
	return !found;
}

static int vulkan(void) {
	uint32_t version = 0;
	VkResult result = vkEnumerateInstanceVersion(&version);
	printf("loader: result %d, Vulkan %u.%u.%u\n", result, VK_API_VERSION_MAJOR(version), VK_API_VERSION_MINOR(version), VK_API_VERSION_PATCH(version));
	uint32_t count = 0;
	result = vkEnumerateInstanceExtensionProperties(NULL, &count, NULL);
	printf("instance extensions: result %d, %u\n", result, count);
	VkExtensionProperties *extensions = calloc(count + 1, sizeof *extensions);
	vkEnumerateInstanceExtensionProperties(NULL, &count, extensions);
	for (uint32_t i = 0; i < count; i++) printf("  %s\n", extensions[i].extensionName);
	VkApplicationInfo application = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_0};
	VkInstanceCreateInfo create = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &application};
	VkInstance instance;
	result = vkCreateInstance(&create, NULL, &instance);
	printf("vkCreateInstance: result %d\n", result);
	if (result) return 1;
	count = 0;
	result = vkEnumeratePhysicalDevices(instance, &count, NULL);
	printf("vkEnumeratePhysicalDevices: result %d, %u found\n", result, count);
	if (result || !count) return 1;
	VkPhysicalDevice *gpus = calloc(count, sizeof *gpus);
	vkEnumeratePhysicalDevices(instance, &count, gpus);
	int refused = 0;
	for (uint32_t i = 0; i < count; i++) {
		VkPhysicalDeviceProperties properties;
		vkGetPhysicalDeviceProperties(gpus[i], &properties);
		float priority = 1;
		VkDeviceQueueCreateInfo queue = {.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &priority};
		VkDeviceCreateInfo asked = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .queueCreateInfoCount = 1, .pQueueCreateInfos = &queue};
		VkDevice device;
		result = vkCreateDevice(gpus[i], &asked, NULL, &device);
		printf("  %s, type %d, Vulkan %u.%u, vkCreateDevice: result %d\n", properties.deviceName, properties.deviceType,
			VK_API_VERSION_MAJOR(properties.apiVersion), VK_API_VERSION_MINOR(properties.apiVersion), result);
		if (result) refused = 1;
		else vkDestroyDevice(device, NULL);
	}
	return refused;
}

// a display on the first device that draws, with no screen
static EGLDisplay display(void) {
	for (int minor = 128; minor < 192; minor++) {
		char path[32];
		snprintf(path, sizeof path, "/dev/dri/renderD%d", minor);
		int device = open(path, O_RDWR | O_CLOEXEC);
		if (device < 0) continue;
		struct gbm_device *memory = gbm_create_device(device);
		if (!memory) { printf("%s: gbm_create_device refused, %m\n", path); continue; }
		EGLDisplay found = eglGetPlatformDisplay(EGL_PLATFORM_GBM_KHR, memory, NULL);
		EGLint major, minor_version;
		if (found == EGL_NO_DISPLAY || !eglInitialize(found, &major, &minor_version)) {
			printf("%s: eglInitialize refused, 0x%x\n", path, eglGetError());
			continue;
		}
		printf("%s: gbm %s, EGL %d.%d, %s\n", path, gbm_device_get_backend_name(memory), major, minor_version, eglQueryString(found, EGL_VENDOR));
		return found;
	}
	printf("no device under /dev/dri draws\n");
	exit(1);
}

static void context(int major, int minor) {
	EGLDisplay shown = display();
	eglBindAPI(EGL_OPENGL_ES_API);
	EGLint wanted[] = {EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE, major == 2 ? EGL_OPENGL_ES2_BIT : EGL_OPENGL_ES3_BIT, EGL_NONE};
	EGLConfig config = EGL_NO_CONFIG_KHR;
	EGLint count = 0;
	EGLBoolean chosen = eglChooseConfig(shown, wanted, &config, 1, &count);
	printf("eglChooseConfig for OpenGL ES %d: %s, %d found, 0x%x\n", major, chosen ? "answered" : "refused", count, eglGetError());
	if (!count) config = EGL_NO_CONFIG_KHR;
	EGLint asked[] = {EGL_CONTEXT_MAJOR_VERSION, major, EGL_CONTEXT_MINOR_VERSION, minor, EGL_NONE};
	EGLContext made = eglCreateContext(shown, config, EGL_NO_CONTEXT, asked);
	printf("eglCreateContext for OpenGL ES %d.%d: ", major, minor);
	if (made == EGL_NO_CONTEXT) { printf("refused, 0x%x\n", eglGetError()); exit(1); }
	if (!eglMakeCurrent(shown, EGL_NO_SURFACE, EGL_NO_SURFACE, made)) { printf("made, eglMakeCurrent refused, 0x%x\n", eglGetError()); exit(1); }
	printf("made\nrenderer: %s, %s\nversion: %s\nshading language: %s\n", glGetString(GL_RENDERER), glGetString(GL_VENDOR),
		glGetString(GL_VERSION), glGetString(GL_SHADING_LANGUAGE_VERSION));
}

// a framebuffer of one texture, whether it may be drawn to
static GLenum target(int width, int height, GLenum format, GLenum type) {
	GLuint texture, buffer;
	glGenTextures(1, &texture);
	glBindTexture(GL_TEXTURE_2D, texture);
	glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
	glTexImage2D(GL_TEXTURE_2D, 0, format, width, height, 0, format, type, NULL);
	GLenum error = glGetError();
	if (error) return error;
	glGenFramebuffers(1, &buffer);
	glBindFramebuffer(GL_FRAMEBUFFER, buffer);
	glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, texture, 0);
	return glCheckFramebufferStatus(GL_FRAMEBUFFER);
}

static int limits(void) {
	context(2, 0);
	static const struct { GLenum name; const char *text; } asked[] = {
		{GL_MAX_TEXTURE_SIZE, "texture size"}, {GL_MAX_RENDERBUFFER_SIZE, "renderbuffer size"},
		{GL_MAX_CUBE_MAP_TEXTURE_SIZE, "cube map size"}, {GL_MAX_TEXTURE_IMAGE_UNITS, "textures in a fragment shader"},
		{GL_MAX_VERTEX_TEXTURE_IMAGE_UNITS, "textures in a vertex shader"}, {GL_MAX_VERTEX_ATTRIBS, "vertex attributes"},
		{GL_MAX_VERTEX_UNIFORM_VECTORS, "vertex uniform vectors"}, {GL_MAX_FRAGMENT_UNIFORM_VECTORS, "fragment uniform vectors"},
		{GL_MAX_VARYING_VECTORS, "varying vectors"}, {GL_NUM_COMPRESSED_TEXTURE_FORMATS, "compressed formats"},
		{GL_IMPLEMENTATION_COLOR_READ_FORMAT, "read back format"}, {GL_IMPLEMENTATION_COLOR_READ_TYPE, "read back type"}};
	for (size_t i = 0; i < sizeof asked / sizeof *asked; i++) {
		GLint value = -1;
		glGetIntegerv(asked[i].name, &value);
		GLenum error = glGetError();
		printf("%s: %d%s\n", asked[i].text, value, error ? ", an error" : "");
	}
	static const struct { GLenum format, type; const char *text; } formats[] = {
		{GL_RGBA, GL_UNSIGNED_BYTE, "RGBA 8888"}, {GL_RGB, GL_UNSIGNED_BYTE, "RGB 888"}, {GL_RGB, GL_UNSIGNED_SHORT_5_6_5, "RGB 565"},
		{GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4, "RGBA 4444"}, {GL_RGBA, GL_UNSIGNED_SHORT_5_5_5_1, "RGBA 5551"},
		{0x80E1, GL_UNSIGNED_BYTE, "BGRA 8888"}, {GL_RGBA, 0x8D61, "RGBA half float"}, {GL_RGBA, GL_FLOAT, "RGBA float"}};
	for (size_t i = 0; i < sizeof formats / sizeof *formats; i++) {
		GLenum status = target(64, 64, formats[i].format, formats[i].type);
		printf("draws to %s: %s, 0x%x\n", formats[i].text, status == GL_FRAMEBUFFER_COMPLETE ? "yes" : "no", status);
	}
	printf("extensions: %s\n", glGetString(GL_EXTENSIONS));
	return 0;
}

static GLuint shader(GLenum kind, const char *source) {
	GLuint made = glCreateShader(kind);
	glShaderSource(made, 1, &source, NULL);
	glCompileShader(made);
	GLint compiled;
	glGetShaderiv(made, GL_COMPILE_STATUS, &compiled);
	if (!compiled) {
		char log[512] = "";
		glGetShaderInfoLog(made, sizeof log, NULL, log);
		printf("a shader does not compile: %s\n", log);
		exit(1);
	}
	return made;
}

static double now(void) {
	struct timespec time;
	clock_gettime(CLOCK_MONOTONIC, &time);
	return time.tv_sec * 1e3 + time.tv_nsec / 1e6;
}

static int draw(void) {
	context(2, 0);
	GLuint program = glCreateProgram();
	glAttachShader(program, shader(GL_VERTEX_SHADER, "attribute vec2 at; void main() { gl_Position = vec4(at, 0.0, 1.0); }"));
	glAttachShader(program, shader(GL_FRAGMENT_SHADER, "precision mediump float; void main() { gl_FragColor = vec4(1.0, 0.5, 0.0, 1.0); }"));
	glBindAttribLocation(program, 0, "at");
	glLinkProgram(program);
	GLint linked;
	glGetProgramiv(program, GL_LINK_STATUS, &linked);
	if (!linked) { printf("the program does not link\n"); return 1; }
	glUseProgram(program);
	static const GLfloat corners[] = {-1, -1, 3, -1, -1, 3};
	glVertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 0, corners);
	glEnableVertexAttribArray(0);
	GLenum status = target(1024, 768, GL_RGBA, GL_UNSIGNED_BYTE);
	if (status != GL_FRAMEBUFFER_COMPLETE) { printf("no 1024x768 target: 0x%x\n", status); return 1; }
	glViewport(0, 0, 1024, 768);
	int wrong = 0;
	for (int i = 0; i < 5; i++) {
		double started = now();
		glClearColor(0, 0, 1, 1);
		glClear(GL_COLOR_BUFFER_BIT);
		glDrawArrays(GL_TRIANGLES, 0, 3);
		glFinish();
		double drawn = now();
		unsigned char pixel[4] = {0};
		glReadPixels(512, 384, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, pixel);
		GLenum error = glGetError();
		printf("frame %d: drawn in %.2f ms, a pixel read back in %.2f ms, %u %u %u %u, error 0x%x\n", i + 1, drawn - started,
			now() - drawn, pixel[0], pixel[1], pixel[2], pixel[3], error);
		if (error || pixel[0] != 255 || pixel[1] < 126 || pixel[1] > 129 || pixel[2] || pixel[3] != 255) wrong = 1;
	}
	printf(wrong ? "the draw is wrong\n" : "the draw is right\n");
	return wrong;
}

int main(int count, char **words) {
	setvbuf(stdout, NULL, _IONBF, 0);
	const char *part = count > 1 ? words[1] : "";
	int major = 0, minor = 0;
	if (!strcmp(part, "devices")) return devices();
	if (!strcmp(part, "vulkan")) return vulkan();
	if (!strcmp(part, "limits")) return limits();
	if (!strcmp(part, "draw")) return draw();
	if (!strcmp(part, "gles") && count > 2 && sscanf(words[2], "%d.%d", &major, &minor) == 2) { context(major, minor); return 0; }
	fprintf(stderr, "usage: gpu-probe devices|vulkan|gles <version>|limits|draw\n");
	return 2;
}
