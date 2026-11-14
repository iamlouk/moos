-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordNestedKindA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : [{] b : Kind [}] [}]}}
