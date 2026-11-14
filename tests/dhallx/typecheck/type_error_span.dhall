-- RUN: %not %dhall %s 2>&1 | FileCheck %s --check-prefix=ERR
--
-- A type error must point at the offending node: the headline keeps the
-- `file:line:col: Type error: ...` shape the other tests grep, and the
-- source line plus a caret follows it.

let f = \(x : Natural) -> x

in  f "hi"

-- ERR: {{.*}}type_error_span.dhall:9:7: Type error: type mismatch: expected Natural, found Text
-- ERR: {{^}}9│ in  f "hi"
-- ERR: {{^}} │       ^^^^
