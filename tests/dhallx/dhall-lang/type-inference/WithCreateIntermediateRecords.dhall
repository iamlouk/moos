-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithCreateIntermediateRecordsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Natural, b : [{] c : Natural [}] [}]}}
