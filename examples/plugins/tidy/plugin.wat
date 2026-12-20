;; A complete Kiln plugin. Build it with `wat2wasm plugin.wat`.
;;
;; Kiln calls `kiln_alloc(length)` for a place to put the input, writes the
;; input there as UTF-8, and calls the command with its address and length. The
;; command returns `address << 32 | length` of its answer, also UTF-8.
(module
  (memory (export "memory") 1)

  ;; Grow the memory so that `size` more bytes fit, and return where they start.
  (func $alloc (export "kiln_alloc") (param $size i32) (result i32)
    (i32.mul
      (memory.grow
        (i32.add (i32.shr_u (local.get $size) (i32.const 16)) (i32.const 1)))
      (i32.const 65536)))

  (func $is_blank (param $byte i32) (result i32)
    (i32.or
      (i32.eq (local.get $byte) (i32.const 32))
      (i32.eq (local.get $byte) (i32.const 9))))

  ;; Copy the text, and go back over blanks whenever a line ends.
  (func (export "trim") (param $from i32) (param $length i32) (result i64)
    (local $to i32) (local $read i32) (local $write i32) (local $byte i32)
    (local.set $to (call $alloc (local.get $length)))
    (block $done
      (loop $next
        (br_if $done (i32.gt_u (local.get $read) (local.get $length)))
        (local.set $byte (i32.const 10))
        (if (i32.lt_u (local.get $read) (local.get $length))
          (then (local.set $byte
            (i32.load8_u (i32.add (local.get $from) (local.get $read))))))
        (if (i32.or
              (i32.eq (local.get $byte) (i32.const 10))
              (i32.eq (local.get $byte) (i32.const 13)))
          (then
            (block $trimmed
              (loop $back
                (br_if $trimmed (i32.eqz (local.get $write)))
                (br_if $trimmed (i32.eqz (call $is_blank (i32.load8_u
                  (i32.add (local.get $to)
                    (i32.sub (local.get $write) (i32.const 1)))))))
                (local.set $write (i32.sub (local.get $write) (i32.const 1)))
                (br $back)))))
        (if (i32.lt_u (local.get $read) (local.get $length))
          (then
            (i32.store8
              (i32.add (local.get $to) (local.get $write)) (local.get $byte))
            (local.set $write (i32.add (local.get $write) (i32.const 1)))))
        (local.set $read (i32.add (local.get $read) (i32.const 1)))
        (br $next)))
    (call $answer (local.get $to) (local.get $write)))

  (func (export "lines") (param $from i32) (param $length i32) (result i64)
    (local $count i32) (local $at i32) (local $end i32)
    (local.set $end (i32.add (local.get $from) (local.get $length)))
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $from) (local.get $end)))
        (if (i32.eq (i32.load8_u (local.get $from)) (i32.const 10))
          (then (local.set $count (i32.add (local.get $count) (i32.const 1)))))
        (local.set $from (i32.add (local.get $from) (i32.const 1)))
        (br $next)))
    ;; Write the number backwards into 16 bytes.
    (local.set $at (i32.add (call $alloc (i32.const 16)) (i32.const 16)))
    (local.set $end (local.get $at))
    (loop $digit
      (local.set $at (i32.sub (local.get $at) (i32.const 1)))
      (i32.store8 (local.get $at)
        (i32.add (i32.const 48) (i32.rem_u (local.get $count) (i32.const 10))))
      (local.set $count (i32.div_u (local.get $count) (i32.const 10)))
      (br_if $digit (local.get $count)))
    (call $answer (local.get $at) (i32.sub (local.get $end) (local.get $at))))

  (func $answer (param $address i32) (param $length i32) (result i64)
    (i64.or
      (i64.shl (i64.extend_i32_u (local.get $address)) (i64.const 32))
      (i64.extend_i32_u (local.get $length)))))
