-- Comments survive formatting (re-emitted on their own line above the node
-- that follows them), and formatting is idempotent (format ∘ format =
-- format).
-- RUN: %dhall --format < %s | %dhall --format | FileCheck %s
-- CHECK: -- header
-- CHECK-NEXT: -- trailing
-- CHECK-NEXT: let x = 1 in x + 1
-- header
let x = 1 -- trailing
in  x + 1
