-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListHeadA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List/head}}
