-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeTwoDifferentA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Bool [}]}}
