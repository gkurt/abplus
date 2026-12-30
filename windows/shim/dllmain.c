/* ucrtbase.dll starts itself, and check-objs.sh makes sure that no object has initialisers (.CRT$XI/XC) to run. */
int _DllMainCRTStartup(void *module, unsigned long reason, void *reserved) { (void)module; (void)reason; (void)reserved; return 1; }
