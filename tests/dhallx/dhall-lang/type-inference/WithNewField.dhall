-- RUN: %dhall --check %lang/tests/type-inference/success/unit/WithNewFieldA.dhall | FileCheck %s

-- CHECK: {{[{] a : Natural, b : Natural [}]}}
