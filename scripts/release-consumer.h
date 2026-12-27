/* Include this after the consumer with its main renamed. Report the actual
 * module inside that same process, including absence for static linkage. */
#undef main
#include <stdio.h>

#ifdef _WIN32
#include <windows.h>
#endif

int main(int argc, char **argv) {
  int result = run_consumer(argc, argv);
  if (result != 0) return result;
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
