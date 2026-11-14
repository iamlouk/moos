-- RUN: %dhall --check %lang/tests/type-inference/success/unit/RecordProjectionByTypeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a : Natural [}]}}
