;; WASI preview1 args echo guest for moos-host: prints each argv entry on
;; its own line (fd_write) and exits with argc as the exit code.
(module
  (import "wasi_snapshot_preview1" "args_sizes_get" (func $asz (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "args_get" (func $agt (param i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "fd_write" (func $fw (param i32 i32 i32 i32) (result i32)))
  (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
  (memory (export "memory") 1)
  ;; iovec at 0 (base/len patched per write), nwritten at 16, argc at 48,
  ;; bufsz at 52, argv pointer array at 56, argv strings at 128, newline at 96
  (data (i32.const 96) "\0a")
  (func $wr (param $base i32) (param $len i32)
    (i32.store (i32.const 0) (local.get $base))
    (i32.store (i32.const 4) (local.get $len))
    (drop (call $fw (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 16))))
  (func (export "_start")
    (local $i i32) (local $p i32) (local $len i32) (local $argc i32)
    (drop (call $asz (i32.const 48) (i32.const 52)))
    (drop (call $agt (i32.const 56) (i32.const 128)))
    (local.set $argc (i32.load (i32.const 48)))
    (local.set $i (i32.const 0))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $argc)))
        (local.set $p (i32.load (i32.add (i32.const 56) (i32.mul (local.get $i) (i32.const 4)))))
        (local.set $len (i32.const 0))
        (block $sdone
          (loop $sl
            (br_if $sdone (i32.eqz (i32.load8_u (i32.add (local.get $p) (local.get $len)))))
            (local.set $len (i32.add (local.get $len) (i32.const 1)))
            (br $sl)))
        (call $wr (local.get $p) (local.get $len))
        (call $wr (i32.const 96) (i32.const 1))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (call $exit (local.get $argc)))
)
