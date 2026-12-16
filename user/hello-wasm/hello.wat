;; User-space WASI preview2 hello app: a plain user task run via the shell
;; `run-wasm /hello-wasm.wasm [args...]` (the CI variant auto-runs it through
;; /chosen/moos,ci-wasm; tests/kernel/wasm/user-app.test runs it from the
;; mounted 9p fs). Exercises the p2 surface over the in-kernel ops: stdio
;; (wasi:cli/stdio stdout + wasi:filesystem fd-write), args
;; (wasi:cli/args), filesystem (path-open/fd-read/fd-close on the 9p share's
;; hello.txt via the preopen dirfd), exit (wasi:cli/exit, code 42).
;; Prints "Hello, World!\n" (the CI grep), one "arg:<argv[i]>" line per arg,
;; then the hello.txt contents. The CI workflow assembles this with wasm-as
;; into hello.wasm next to this file (gitignored).
(module
  (import "wasi:cli/stdio@0.2.0" "stdout" (func $stdout (result i32)))
  (import "wasi:cli/args@0.2.0" "args-sizes-get" (func $asz (param i32 i32) (result i32)))
  (import "wasi:cli/args@0.2.0" "args-get" (func $agt (param i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-close" (func $fd_close (param i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "path-open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi:cli/exit@0.2.0" "exit" (func $exit (param i32)))
  (memory (export "memory") 1)
  ;; data: 256 "Hello, World!\n", 272 "arg:", 276 "\n", 288 "hello.txt"
  (data (i32.const 256) "Hello, World!\n")
  (data (i32.const 272) "arg:")
  (data (i32.const 276) "\n")
  (data (i32.const 288) "hello.txt")
  ;; scratch: argc 300, bufsize 304, nwritten/nread 320, out fd 324,
  ;; argv ptrs 336 (9*4), argv buf 1024, read buf 2048; iovecs at 0..24
  (func $emit (param $ptr i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $ptr))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fd_write (call $stdout) (i32.const 0) (i32.const 1) (i32.const 320))))
  (func (export "_start") (local $i i32) (local $argc i32) (local $p i32) (local $n i32)
    (call $emit (i32.const 256) (i32.const 14))
    ;; args: print one "arg:<s>" line per argv entry (argv[0] = module path)
    (drop (call $asz (i32.const 300) (i32.const 304)))
    (drop (call $agt (i32.const 336) (i32.const 1024)))
    (local.set $argc (i32.load (i32.const 300)))
    (local.set $i (i32.const 0))
    (block $done
      (loop $args
        (br_if $done (i32.ge_u (local.get $i) (local.get $argc)))
        (local.set $p (i32.load (i32.add (i32.const 336) (i32.mul (local.get $i) (i32.const 4)))))
        (local.set $n (i32.const 0))
        (block $nend
          (loop $scan
            (br_if $nend (i32.eqz (i32.load8_u (i32.add (local.get $p) (local.get $n)))))
            (local.set $n (i32.add (local.get $n) (i32.const 1)))
            (br $scan)))
        (i32.store (i32.const 0) (i32.const 272))
        (i32.store (i32.const 4) (i32.const 4))
        (i32.store (i32.const 8) (local.get $p))
        (i32.store (i32.const 12) (local.get $n))
        (i32.store (i32.const 16) (i32.const 276))
        (i32.store (i32.const 20) (i32.const 1))
        (drop (call $fd_write (call $stdout) (i32.const 0) (i32.const 3) (i32.const 320)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $args)))
    ;; fs: path-open "hello.txt" on the preopen dirfd 3 (rights = FD_READ),
    ;; fd-read it whole, write the contents to stdout, close
    (drop (call $path_open (i32.const 3) (i32.const 0) (i32.const 288) (i32.const 9)
               (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 324)))
    (i32.store (i32.const 32) (i32.const 2048))
    (i32.store (i32.const 36) (i32.const 64))
    (drop (call $fd_read (i32.load (i32.const 324)) (i32.const 32) (i32.const 1) (i32.const 320)))
    (call $emit (i32.const 2048) (i32.load (i32.const 320)))
    (drop (call $fd_close (i32.load (i32.const 324))))
    (call $exit (i32.const 42))
  )
)
