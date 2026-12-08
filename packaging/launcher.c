/* foenixZones.app main executable.
 *
 * Embeds Python so the running process *is* the app bundle: macOS then shows
 * "foenixZones" in Privacy & Security and applies the permission to it. (A shell
 * script that execs python3 runs as "Python" instead.)
 *
 * The Python runtime is bundled in Contents/Frameworks/Python.framework, so the app
 * does not need Python or PyObjC installed on the Mac it runs on.
 *
 *   foenixZones [args]        -> python -m foenixzones.daemon [args]
 *   foenixZones -m mod [args] -> python -m mod [args]  (used to start the editor/settings)
 */
#include <Python.h>
#include <libgen.h>
#include <limits.h>
#include <mach-o/dyld.h>
#include <stdlib.h>
#include <string.h>

#ifndef PY_VERSION_DIR
#error "build with -DPY_VERSION_DIR=\"3.13\""
#endif

int main(int argc, char **argv) {
    char exe[PATH_MAX], real[PATH_MAX], path[PATH_MAX + 64];
    uint32_t size = sizeof(exe);
    if (_NSGetExecutablePath(exe, &size) == 0 && realpath(exe, real)) {
        char *macos = dirname(real); /* .../Contents/MacOS */
        snprintf(path, sizeof(path), "%s/../Frameworks/Python.framework/Versions/%s", macos, PY_VERSION_DIR);
        char home[PATH_MAX];
        if (realpath(path, home))
            setenv("PYTHONHOME", home, 1);
        snprintf(path, sizeof(path), "%s/../Resources", macos);
        char res[PATH_MAX];
        setenv("PYTHONPATH", realpath(path, res) ? res : path, 1);
    }
    /* Isolate from any Python installed on the Mac, and never write .pyc files into
     * the signed bundle (they are precompiled at build time). */
    setenv("PYTHONNOUSERSITE", "1", 1);
    setenv("PYTHONDONTWRITEBYTECODE", "1", 1);
    unsetenv("PYTHONSTARTUP");
    unsetenv("PYTHONEXECUTABLE");

    if (argc > 1 && strcmp(argv[1], "-m") == 0)
        return Py_BytesMain(argc, argv);
    char **args = malloc(sizeof(char *) * (argc + 3));
    args[0] = argv[0];
    args[1] = "-m";
    args[2] = "foenixzones.daemon";
    for (int i = 1; i < argc; i++)
        args[i + 2] = argv[i];
    args[argc + 2] = NULL;
    return Py_BytesMain(argc + 2, args);
}
