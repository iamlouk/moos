-- XFAIL: *
-- RUN: %dhall --check %lang/tests/alpha-normalization/success/regression/preludeBoolFoldB.dhall | FileCheck --match-full-lines %s

-- CHECK: {{.*}}
