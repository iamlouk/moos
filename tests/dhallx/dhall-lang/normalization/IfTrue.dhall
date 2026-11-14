-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IfTrueA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{1}}
