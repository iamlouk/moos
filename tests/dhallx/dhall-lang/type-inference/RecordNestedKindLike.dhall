-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordNestedKindLikeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : [{] b : Kind [}] [}]}}
