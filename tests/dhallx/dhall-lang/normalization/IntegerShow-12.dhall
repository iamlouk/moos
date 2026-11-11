-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerShow-12A.dhall | FileCheck %s

-- CHECK: {{"-12"}}
