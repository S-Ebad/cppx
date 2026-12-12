# cppx

A lightweight C/C++ project helper written in Rust.

cppx is **not a replacement for CMake**. It's designed to simplify common CMake workflows while keeping `CMakeLists.txt` as the source of truth.

> CMake owns the project. cppx owns the workflow.

Projects created with cppx remain normal CMake projects and can be built without cppx.

## Current Features

- Generate C/C++ projects: executable, static library, or header-only
- Optional `.clangd` config generation
- Build projects through CMake, with debug/release output directories
- Build and run the project's executable with `cppx run`, optionally passing extra args through
- Clean build artifacts
- Automatic project discovery (walks upward, preferring the directory with `.cppx.json`, then the nearest `CMakeLists.txt`)
- Persistent per-project settings via `.cppx.json`, merged with CLI flags (`CLI > config > default`)
- Choose a CMake generator (Ninja or Unix Makefiles)
- Parallel builds (every core by default; `-j N` to limit it, `-j 0` or `--parallel` for every core)
- Pass CMake cache variables (`-D`) and raw passthrough args to both the configure and build steps

## Usage

### Create a project

```bash
cppx new <PROJECT>
```

`PROJECT` is a positional path. The directory is created at that location, and the project name is taken from its final path component unless `--name` is given.
If you only pass `--std`, the language is inferred from it. If you pass both `--lang` and `--std`, they must be compatible (e.g. `--lang c --std c++20` is rejected).

Examples:

```bash
cppx new hello
cppx new hello --lang cpp --std c++23
cppx new mylib --type library --lang c
cppx new mylib --type header-only
```

- `exe` projects get a `src/` directory with a generated main source file, and an executable-oriented `CMakeLists.txt`. This is the runnable target.
- `library` projects get a public header (`include/main.hpp`, or `main.h` for C) and a matching `src/` file, with no `main` symbol, so the library can be linked into an executable without colliding. There's nothing to run here.
- `header-only` projects put the library code in `include/main.hpp` (or `main.h` for C). A scratch source file is also generated at the project root purely to sanity-test the header, but it's gitignored and never committed. `CMakeLists.txt` only builds a runnable test executable from it if that file happens to be present, so cloning the repo elsewhere won't break the build even without the scratch file.

Project names may only contain ASCII letters, digits, `-` and `_`, and can't start with `-`. Anything else (spaces, dots, `+`, ...) is rejected, whether the name comes from `--name` or from the directory. The name is used as-is for the CMake project and target. For C/C++ identifiers (namespaces, function prefixes, header guards) `-` becomes `_`, and a leading digit gets a `_` prefix.

`--compiler gcc|clang` picks the compiler. It's stored in `.cppx.json` (as a `cmake-options` entry) rather than in `CMakeLists.txt`, so the project still builds with any toolchain and can be pulled into another project with `add_subdirectory`. Without it, CMake chooses as usual (honouring `CC`/`CXX`).

Either way, `git init` is run automatically in the new directory, and a `.cppx.json` is written with the resolved settings, including which target (if any) is runnable.

---

### Build a project

From inside a project:

```bash
cppx build
```

Or specify a project explicitly:

```bash
cppx build --project path/to/project
```

Build output goes under a configurable build directory, split into a `Debug`/`Release` subdirectory. On first build, cppx runs `cmake -B` to configure; subsequent builds skip configuration if a cache already exists.

Because of that, `-G`, `-D` and `--config-args` only take effect when configuring. If the project is already configured, cppx warns that they were ignored. Pass `--reconfigure` to apply them. CMake refuses to change generators on an existing cache, so to switch generators run `cppx clean` first.

A `compile_commands.json` symlink is created in the build directory itself (`build/compile_commands.json`, pointing into the active profile) for editor tooling. On Windows it's copied instead, since symlinks need extra privileges there. It deliberately isn't placed in the project root: the file contains absolute paths, so keeping it in the gitignored build directory stops it from being committed. clangd looks in `build/` but not in `build/Debug` or `build/Release`, hence the symlink.

Extra arguments can be passed straight to CMake with `--config-args` (configure step) and `--build-args` (build step). Use the `=` form for values starting with a dash, e.g. `--build-args=-v`.

Examples:

```bash
cppx build --parallel
cppx build --profile release -j 8
cppx build -D CMAKE_EXPORT_COMPILE_COMMANDS=ON --reconfigure
cppx build --clean-first
cppx build --build-args=--verbose
```

---

### Run a project

```bash
cppx run
```

`cppx run` builds (accepting every `build` flag) and then runs the project's configured target. Arguments after `--` go to your program, and its exit code becomes cppx's exit code:

```bash
cppx run --profile release -- --some-flag
```

If the program is killed by a signal, cppx exits with `128 + signal`, the way shells report it.

Library projects, and header-only projects with no scratch test file present, have nothing to run. cppx will tell you so rather than guessing.

---

### Clean build artifacts

```bash
cppx clean
```

```bash
cppx clean --project path/to/project
```

Removes the build directory. Fails if there isn't one, and refuses to delete anything that isn't strictly inside the project (including a build directory that is a symlink pointing elsewhere).

---

### Project configuration (`.cppx.json`)

Configuration is done by editing `.cppx.json` directly. There's no `cppx config` command. `cppx new` writes one with the resolved settings, and `cppx build`, `cppx run` and `cppx clean` read it automatically. CLI flags always take priority over it, and defaults are used for anything neither specifies. A partial file is fine, so you only need to list the keys you want to change, but unknown keys (usually typos) are an error. To remove config entirely, delete the file.

```json
{
  "run-target": "hello",
  "generator": "ninja",
  "jobs": 0,
  "build-dir": "build",
  "build-type": "release",
  "cmake-options": ["CMAKE_CXX_COMPILER=clang++"]
}
```

| Key | Default | Meaning |
| --- | --- | --- |
| `run-target` | `null` | CMake target that `cppx run` builds and executes. `null` means nothing to run. Same naming rules as project names. |
| `generator` | `null` | `makefile` or `ninja`. `null` lets CMake choose. |
| `jobs` | `0` | Parallel build jobs. `0` means every core on whatever machine builds it. |
| `build-dir` | `"build"` | Build directory, relative to the project root. Must be inside the project (no absolute paths, no `..`, not the root itself). |
| `build-type` | `"debug"` | `debug` or `release`. |
| `cmake-options` | `[]` | Extra `-D` cache variables passed when configuring. |

Values are spelled the same as on the command line. The capitalised spellings older versions wrote (`"Ninja"`, `"Debug"`) are still accepted.

`run-target` is set automatically at project creation, but edit it if you rename or restructure targets in `CMakeLists.txt`, since cppx never tries to guess it from the CMake files.

Changes to `generator` and `cmake-options` only apply when CMake configures, so run `cppx build --reconfigure` (or `cppx clean` for a generator change) afterwards.
