-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecursiveRecordMergeTwoTypesA.dhall | FileCheck %s

-- CHECK: {{[{] x : Type, y : Type [}]}}
