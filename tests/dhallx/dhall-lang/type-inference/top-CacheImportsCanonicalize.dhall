-- XFAIL: *
-- RUN: %dhall --check %lang/tests/type-inference/success/CacheImportsCanonicalizeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Natural}}
