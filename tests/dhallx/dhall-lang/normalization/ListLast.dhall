-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLastA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List/last}}
