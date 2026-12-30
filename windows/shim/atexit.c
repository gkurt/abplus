/* For an .exe. A DLL would need a table of its own, run when it is unloaded; the Blood core doesn't use atexit. */
__declspec(dllimport) int _crt_atexit(void (*)(void));
int atexit(void (*f)(void)) { return _crt_atexit(f); }
