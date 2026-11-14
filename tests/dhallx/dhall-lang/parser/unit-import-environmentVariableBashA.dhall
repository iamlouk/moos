-- RUN: %dhall --parse %lang/tests/parser/success/unit/import/environmentVariableBashA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{env:FOO}}
