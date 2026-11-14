-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListReverseA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List/reverse}}
