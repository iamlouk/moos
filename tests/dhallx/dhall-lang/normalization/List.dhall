-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List}}
