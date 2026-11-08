-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IntegerShow12A.dhall | FileCheck %s

-- CHECK: {{"\+12"}}
