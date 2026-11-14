-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionValueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] x : [{][}] [}]}}
