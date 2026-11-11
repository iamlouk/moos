-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RightBiasedRecordMergeTwoTypesA.dhall | FileCheck %s

-- CHECK: {{[{] x : Type [}]}}
