-- RUN: %dhall --check %lang/tests/type-inference/success/simple/combineMixedRecordsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] bar : Type, foo : Natural [}]}}
