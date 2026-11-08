-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/AssertAlphaA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
