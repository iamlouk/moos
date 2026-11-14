-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeMixedKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Type [}]}}
