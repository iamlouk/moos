-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordNestedTypeLikeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : [{] b : Type [}] [}]}}
