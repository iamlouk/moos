-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeTwoTypesA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : Type [}]}}
