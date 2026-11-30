-- RUN: %dhall --format < %s | FileCheck %s
-- CHECK: let f = \x : Text -> x
-- CHECK-NEXT: in
-- CHECK-NEXT:    f
-- CHECK-NEXT:      "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
-- CHECK-NEXT:      1
let f = \(x : Text) -> x in f "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" 1
