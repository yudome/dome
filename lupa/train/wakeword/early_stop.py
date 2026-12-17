import copy
import logging
import math
import time

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F
from torch.utils.data import DataLoader

from livekit.wakeword_train import data as D
from livekit.wakeword_train import loop as L
from livekit.wakeword_train.augment import GpuNoise, augment
from livekit.wakeword_train.nn import FRAME

logger = logging.getLogger(__name__)

VAL_X = None
VAL_Y = None
EVAL_EVERY = 1000
PATIENCE = 3
MIN_IMPROVE = 1e-4


def set_validation(xs: torch.Tensor, ys: np.ndarray) -> None:
    global VAL_X, VAL_Y
    VAL_X = xs
    VAL_Y = np.asarray(ys, dtype=np.int64)


def _auc(labels: np.ndarray, scores: np.ndarray) -> float:
    order = np.argsort(scores, kind="mergesort")
    ranks = np.empty(len(scores), dtype=np.float64)
    sorted_scores = scores[order]
    i = 0
    while i < len(scores):
        j = i + 1
        while j < len(scores) and sorted_scores[j] == sorted_scores[i]:
            j += 1
        ranks[order[i:j]] = (i + j - 1) / 2.0 + 1.0
        i = j
    pos = labels == 1
    n_pos = int(pos.sum())
    n_neg = len(labels) - n_pos
    if n_pos == 0 or n_neg == 0:
        return 0.5
    return float((ranks[pos].sum() - n_pos * (n_pos + 1) / 2.0) / (n_pos * n_neg))


@torch.no_grad()
def validation_auc(ema: nn.Module, device: str) -> float:
    assert VAL_X is not None and VAL_Y is not None
    ema.eval()
    scores = []
    for i in range(0, len(VAL_X), 32):
        xb = VAL_X[i : i + 32].to(device, non_blocking=True).float() / 32767.0
        logits = ema(xb)
        scores.append(logits.max(dim=1).values.cpu())
    s = torch.cat(scores).numpy()
    return _auc(VAL_Y, s)


def train(
    det,
    dataset,
    cfg,
    device: str | None = None,
    log_every: int = 500,
    teacher=None,
    progress=None,
):
    device = device or L.default_device()
    torch.manual_seed(cfg.seed)
    noise = GpuNoise(np.asarray(D.noise_pool()), device)
    rirs = torch.from_numpy(D.rir_pool()).to(device)
    det.to(device).train()
    top = cfg.ft_top_blocks
    frozen = top is not None and top <= 0
    for p in det.encoder.parameters():
        p.requires_grad_(top is None)
    if frozen:
        det.encoder.eval()
    elif top is not None:
        for m in [*list(det.encoder.blocks)[-top:], det.encoder.out]:
            for p in m.parameters():
                p.requires_grad_(True)
    if teacher is not None:
        teacher = teacher.to(device).eval()
        for p in teacher.parameters():
            p.requires_grad_(False)
    head_params = [*det.head.parameters(), *det.norm.parameters()]
    groups = [{"params": head_params, "lr": cfg.lr_head}]
    enc_params = [p for p in det.encoder.parameters() if p.requires_grad]
    if enc_params:
        groups.append({"params": enc_params, "lr": cfg.lr_encoder})
    opt = torch.optim.AdamW(groups, weight_decay=cfg.weight_decay)
    sched = torch.optim.lr_scheduler.LambdaLR(
        opt,
        lambda s: min(1.0, (s + 1) / cfg.warmup)
        * 0.5
        * (1 + math.cos(math.pi * min(1.0, s / cfg.steps))),
    )
    D.load_clipsets(dataset)
    ema = copy.deepcopy(det).eval()
    for p in ema.parameters():
        p.requires_grad_(False)
    dl = DataLoader(
        L._Stream(dataset, cfg),
        batch_size=None,
        num_workers=cfg.workers,
        prefetch_factor=4,
        persistent_workers=cfg.workers > 0,
        timeout=900 if cfg.workers > 0 else 0,
        pin_memory=device == "cuda",
    )
    B = cfg.n_pos + cfg.n_adv + cfg.n_speech + cfg.n_noise
    noise_only = torch.zeros(B, dtype=torch.bool, device=device)
    if cfg.n_noise:
        noise_only[-cfg.n_noise :] = True
    gen = torch.Generator(device=device).manual_seed(cfg.seed)
    ends = torch.from_numpy(det.encoder.frame_end_samples(L.W // FRAME)[-L.K :]).to(device)
    kd_rows = torch.ones(B, device=device)
    kd_rows[cfg.n_pos : cfg.n_pos + cfg.n_adv] = 0.0
    best_auc = -1.0
    best_step = 0
    best_state = None
    stale = 0
    stopped = False
    t0, hist = time.time(), []
    for step, (x, pend, bab) in enumerate(dl):
        if step >= cfg.steps:
            break
        x = x.to(device, non_blocking=True).float() / 32767
        bab = bab.to(device, non_blocking=True).float() / 32767
        pend = pend.to(device, non_blocking=True)
        xa, _ = augment(x, cfg.aug, noise, rirs, babble=bab, gen=gen, noise_only=noise_only)
        if frozen:
            with torch.no_grad():
                f = det.encoder(xa)
        else:
            f = det.encoder(xa)
        logits = det.head_windows(f, last=L.K)
        y, valid = L._labels(pend, ends)
        wneg = cfg.neg_weight[0] + (cfg.neg_weight[1] - cfg.neg_weight[0]) * step / cfg.steps
        w = valid * torch.where(y > 0, torch.ones_like(y), torch.full_like(y, wneg))
        bce = F.binary_cross_entropy_with_logits(logits.float(), y, reduction="none")
        loss = (bce * w).sum() / w.sum()
        if teacher is not None:
            with torch.no_grad():
                tl = teacher(xa, last=L.K).float()
                scored = torch.isfinite(tl).float()
                soft = torch.sigmoid(torch.nan_to_num(tl) / cfg.kd_temp)
            kd = F.binary_cross_entropy_with_logits(
                logits.float() / cfg.kd_temp, soft, reduction="none"
            )
            kd_mask = kd_rows[:, None] * scored
            kd = (kd * kd_mask).sum() / kd_mask.sum().clamp(min=1.0)
            loss = loss + cfg.kd_weight * cfg.kd_temp**2 * kd
        opt.zero_grad(set_to_none=True)
        loss.backward()
        nn.utils.clip_grad_norm_([p for g in opt.param_groups for p in g["params"]], 5.0)
        opt.step()
        sched.step()
        d = min(cfg.ema, (1 + step) / (10 + step))
        with torch.no_grad():
            for (k, e), p in zip(ema.state_dict().items(), det.state_dict().values()):
                if e.dtype.is_floating_point and not k.split(".")[-1].startswith("mel_"):
                    e.mul_(d).add_(p.detach(), alpha=1 - d)
                else:
                    e.copy_(p)
        hist.append(loss.detach().item())
        if progress:
            progress(step + 1, cfg.steps)
        if (step + 1) % log_every == 0:
            logger.info(
                "step %d/%d  loss %.4f  %.2fs/step",
                step + 1,
                cfg.steps,
                np.mean(hist[-log_every:]),
                (time.time() - t0) / (step + 1),
            )
        if VAL_X is not None and (step + 1) % EVAL_EVERY == 0:
            auc = validation_auc(ema, device)
            improved = auc > best_auc + MIN_IMPROVE
            if improved:
                best_auc = auc
                best_step = step + 1
                best_state = {k: v.detach().cpu().clone() for k, v in ema.state_dict().items()}
                stale = 0
            else:
                stale += 1
            logger.info(
                "val step %d auc %.4f best %.4f@%d stale %d/%d",
                step + 1,
                auc,
                best_auc,
                best_step,
                stale,
                PATIENCE,
            )
            if stale >= PATIENCE:
                logger.info("early stop at step %d (best %d auc %.4f)", step + 1, best_step, best_auc)
                stopped = True
                break
    if best_state is not None:
        ema.cpu()
        ema.load_state_dict(best_state)
        logger.info(
            "selected best checkpoint step %d auc %.4f (ran %d, stopped=%s)",
            best_step,
            best_auc,
            len(hist),
            stopped,
        )
    return ema
