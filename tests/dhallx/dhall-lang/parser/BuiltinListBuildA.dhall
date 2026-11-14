-- RUN: %dhall --parse %lang/tests/parser/success/unit/BuiltinListBuildA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List/Build}}
