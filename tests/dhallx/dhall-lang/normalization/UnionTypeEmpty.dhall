-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/UnionTypeEmptyA.dhall | FileCheck %s

-- CHECK: {{<>}}
