-- Regression: record-type fields normalized to ListType/OptionalType (after
-- let-inlining normalizes the body) must typecheck
-- RUN: %dhall --check < %s | FileCheck %s
-- CHECK: { a : Optional Text, b : List Natural }
let S = { a : Optional Text, b : List Natural }
in  { a = Some "x", b = [ 1 ] } : S
