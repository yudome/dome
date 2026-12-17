import os
import runpy
import sys

import faster_coco_eval

faster_coco_eval.init_as_pycocotools()
script = sys.argv[1]
sys.path.insert(0, os.path.dirname(os.path.abspath(script)))
sys.argv = sys.argv[1:]

import torch
import src.solver.det_engine as de
import src.solver.det_solver as ds

_orig_evaluate = de.evaluate
_orig_train = de.train_one_epoch


def _evaluate(*args, **kwargs):
    result = _orig_evaluate(*args, **kwargs)
    torch.cuda.empty_cache()
    return result


def _train(*args, **kwargs):
    result = _orig_train(*args, **kwargs)
    torch.cuda.empty_cache()
    return result


de.evaluate = _evaluate
ds.evaluate = _evaluate
de.train_one_epoch = _train
ds.train_one_epoch = _train
runpy.run_path(script, run_name="__main__")
