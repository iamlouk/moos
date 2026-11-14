-- RUN: %dhall --normalize %lang/tests/normalization/success/WithRecordValueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{[{] a = [{] c = 2 [}] [}]}}
