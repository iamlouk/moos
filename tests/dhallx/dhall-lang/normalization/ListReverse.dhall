-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListReverseA.dhall | FileCheck %s

-- CHECK: {{List/reverse}}
