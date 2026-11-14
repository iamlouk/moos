-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Integer}}
