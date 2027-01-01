struct vdso_ts {
    long sec;
    long nsec;
};

struct vvar {
    unsigned seq;
    unsigned mult;
    unsigned shift;
    long base_sec;
    long base_nsec;
    long base_tsc;
    unsigned calls;
    unsigned pad[3];
};

extern const char __ehdr_start[];
static struct vvar *vvar_page(void) {
    return (struct vvar *)(__ehdr_start + 0x8000);
}

static unsigned long rdtsc(void) {
    unsigned lo, hi;
    __asm__ __volatile__("rdtsc" : "=a"(lo), "=d"(hi));
    return ((unsigned long)hi << 32) | lo;
}

long __vdso_clock_gettime(long clock, struct vdso_ts *ts) {
    struct vvar *v = vvar_page();
    unsigned seq = __atomic_load_n(&v->seq, __ATOMIC_ACQUIRE);
    if (seq & 1 || v->mult == 0) {
        return -1;
    }
    unsigned long delta = rdtsc() - v->base_tsc;
    unsigned long nsec = v->base_nsec + ((delta * v->mult) >> v->shift);
    long sec = v->base_sec;
    while (nsec >= 1000000000UL) {
        nsec -= 1000000000UL;
        sec += 1;
    }
    __atomic_add_fetch(&v->calls, 1, __ATOMIC_RELAXED);
    ts->sec = sec;
    ts->nsec = nsec;
    return 0;
}

long __vdso_gettimeofday(struct vdso_ts *ts, void *tz) {
    if (ts == 0) {
        return 0;
    }
    return __vdso_clock_gettime(0, ts);
}
