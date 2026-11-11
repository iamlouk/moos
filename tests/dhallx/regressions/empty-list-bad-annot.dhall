-- RUN: %not %dhall --check < %s 2>&1 | FileCheck %s
-- CHECK: empty list annotation must be a List type
[] : Text
