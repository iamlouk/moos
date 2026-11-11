-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionByTypeA.dhall | FileCheck %s

-- CHECK: {{[{] a : Natural [}]}}
