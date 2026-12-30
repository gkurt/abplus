/* Rust's std reads the command line with GetCommandLineW, so main gets no arguments. */
#pragma comment(lib, "ucrt")
#pragma comment(lib, "vcruntime")
int main(int, char **);
__declspec(dllimport) __declspec(noreturn) void exit(int);
void mainCRTStartup(void) { static char *none[1]; exit(main(0, none)); }
