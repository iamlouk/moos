-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerShow-12A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"-12"}}
