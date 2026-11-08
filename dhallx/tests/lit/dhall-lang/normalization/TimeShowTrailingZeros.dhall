-- XFAIL: *
-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/TimeShowTrailingZerosA.dhall | FileCheck %s

-- CHECK: {{"12:00:00\.100"}}
