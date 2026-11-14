-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/CacheImportsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
