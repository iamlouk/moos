-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordProjectionByTypeNonEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = 10, b = Some 10 [}]}}
