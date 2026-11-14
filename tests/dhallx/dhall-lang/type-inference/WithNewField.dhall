-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithNewFieldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Natural, b : Natural [}]}}
