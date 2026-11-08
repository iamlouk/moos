-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/unit/AssertTrivialA.dhall | FileCheck %s

-- CHECK: {{[{][}]}}
