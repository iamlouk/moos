-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLengthA.dhall | FileCheck %s

-- CHECK: {{List/length}}
