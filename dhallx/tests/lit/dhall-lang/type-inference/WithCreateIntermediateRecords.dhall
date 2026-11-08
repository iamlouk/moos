-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithCreateIntermediateRecordsA.dhall | FileCheck %s

-- CHECK: {{[{] a : Natural, b : [{] c : Natural [}] [}]}}
