;; WASI p2 seek guest for moos-host: path-open "seek.txt" through the
;; preopen dir, fd-seek(fd, 4, SEEK_SET), fd-read 4 bytes, write them to
;; stdout, close, exit 0. Expects seek.txt = "0123456789" -> prints "4567".
;; The runner serves fd-seek through the hosted syscall layer (SYS_SEEK).
(module
  (import "wasi:filesystem/filesystem@0.2.0" "path-open" (func $path_open (param i32 i32 i32 i32 i32 i64 i64 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-seek" (func $fd_seek (param i32 i64 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-read" (func $fd_read (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-write" (func $fd_write (param i32 i32 i32 i32) (result i32)))
  (import "wasi:filesystem/filesystem@0.2.0" "fd-close" (func $fd_close (param i32) (result i32)))
  (import "wasi:cli/exit@0.2.0" "exit" (func $exit (param i32)))
  (memory (export "memory") 1)
  ;; "seek.txt" at 300; iovec read at 8 (buf 200, len 4); iovec write at 0
  (data (i32.const 300) "seek.txt")
  (func (export "_start")
    (local $fd i32)
    ;; path-open(preopen=3, flags=0, "seek.txt"@300 len 8, oflags 0, rights FD_READ=2, fdflags 0, out 100)
    (drop (call $path_open (i32.const 3) (i32.const 0) (i32.const 300) (i32.const 8)
      (i32.const 0) (i64.const 2) (i64.const 0) (i32.const 0) (i32.const 100)))
    (local.set $fd (i32.load (i32.const 100)))
    ;; fd-seek(fd, 4, whence SET=0, new-offset out 108)
    (drop (call $fd_seek (local.get $fd) (i64.const 4) (i32.const 0) (i32.const 108)))
    ;; fd-read(fd, iovec@8, 1, nread@104)
    (i32.store (i32.const 8) (i32.const 200))
    (i32.store (i32.const 12) (i32.const 4))
    (drop (call $fd_read (local.get $fd) (i32.const 8) (i32.const 1) (i32.const 104)))
    ;; fd-write(1, iovec@0, 1, nwritten@16)
    (i32.store (i32.const 0) (i32.const 200))
    (i32.store (i32.const 4) (i32.load (i32.const 104)))
    (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 16)))
    (drop (call $fd_close (local.get $fd)))
    (call $exit (i32.const 0)))
)
