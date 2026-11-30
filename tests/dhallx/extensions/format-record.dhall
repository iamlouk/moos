-- RUN: %dhall --format < %s | FileCheck %s
-- a record that does not fit in 80 columns breaks one field per line
-- CHECK: { a = 1
-- CHECK-NEXT: , bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb =
-- CHECK-NEXT:   2
-- CHECK-NEXT: }
{ a = 1, bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb = 2 }
