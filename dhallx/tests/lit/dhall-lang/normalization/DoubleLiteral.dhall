-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/DoubleLiteralA.dhall | FileCheck %s

-- CHECK: {{1\.2}}
