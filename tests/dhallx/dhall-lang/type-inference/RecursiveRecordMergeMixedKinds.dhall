-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeMixedKindsA.dhall | FileCheck %s

-- CHECK: {{[{] x : Bool, y : Type [}]}}
