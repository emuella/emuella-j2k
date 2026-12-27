/* Report the library in the consumer process, including absence for static linkage. */
#include <stdio.h>

#ifdef _WIN32
#include <windows.h>
#endif

static int report_loaded_module(void) {
#ifdef _WIN32
  HMODULE module = GetModuleHandleA("emuella_j2k_capi.dll");
  if (module != NULL) {
    char path[MAX_PATH];
    DWORD length = GetModuleFileNameA(module, path, MAX_PATH);
    if (length == 0 || length >= MAX_PATH) return 1;
    printf("loaded=%s\n", path);
  }
#else
  FILE *maps = fopen("/proc/self/maps", "r");
  if (maps == NULL) return 1;
  char line[8192];
  while (fgets(line, sizeof(line), maps)) {
    char *path = strchr(line, '/');
    if (path && strstr(path, "/libemuella_j2k_capi.so")) printf("loaded=%s", path);
  }
  if (ferror(maps) || fclose(maps) != 0) return 1;
#endif
  return 0;
}
