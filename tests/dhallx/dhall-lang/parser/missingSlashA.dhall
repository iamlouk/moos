-- XFAIL: *
-- RUN: %dhall --parse %lang/tests/parser/success/missingSlashA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{.*}}
