-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TextShowEmptyA.dhall | FileCheck %s

-- CHECK: {{""""}}
