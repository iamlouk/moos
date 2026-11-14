-- RUN: %dhall --parse %lang/tests/parser/success/builtinNameAsFieldA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let Prelude = https://prelude\.dhall-lang\.org/package\.dhall in Prelude\.List\.map}}
