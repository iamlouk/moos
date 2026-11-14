-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IfFalseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{2}}
