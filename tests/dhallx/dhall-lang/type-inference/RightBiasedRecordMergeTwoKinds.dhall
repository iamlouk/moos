-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeTwoKindsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Kind [}]}}
