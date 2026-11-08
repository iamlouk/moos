-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/AssertSimpleA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
