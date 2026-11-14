-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeMixedKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Bool, y : Type [}]}}
