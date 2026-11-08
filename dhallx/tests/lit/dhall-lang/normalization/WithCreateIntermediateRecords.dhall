-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/WithCreateIntermediateRecordsA.dhall | FileCheck %s

-- CHECK: {{[{] a = 5, b\.c = 10 [}]}}
