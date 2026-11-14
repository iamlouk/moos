-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerShow12A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"\+12"}}
