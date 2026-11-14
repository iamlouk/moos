-- RUN: %not %dhall %s 2>&1 | FileCheck %s --check-prefix=ERR
--
-- A record annotation mismatch names the first field that disagrees instead
-- of dumping both record types in full.

{ a = 1, b = "x", c = { d = 2 } } : { a : Natural, b : Natural, c : { d : Natural } }

-- ERR: Type error: annotation mismatch: b: expected Natural, found Text
