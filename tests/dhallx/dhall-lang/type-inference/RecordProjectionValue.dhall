-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionValueA.dhall | FileCheck %s

-- CHECK: {{[{] x : [{][}] [}]}}
