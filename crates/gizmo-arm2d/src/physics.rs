use std::f32::consts::PI;

/// Physical parameters for a coupled 2-DOF planar robot arm.
#[derive(Clone, Copy, Debug)]
pub struct ArmParams {
    pub l1: f32,
    pub l2: f32,
    pub m1: f32,
    pub m2: f32,
    pub damping: f32,
    pub gravity: f32,
    pub tau_max: f32,
}

impl Default for ArmParams {
    fn default() -> Self {
        Self {
            l1: 1.0,
            l2: 0.85,
            m1: 1.0,
            m2: 0.75,
            damping: 0.18,
            gravity: 9.81,
            tau_max: 65.0,
        }
    }
}

/// Per-joint PID controller gains and state.
#[derive(Clone, Copy, Debug)]
pub struct PidJoint {
    pub setpoint_rad: f32,
    pub kp: f32,
    pub ki: f32,
    pub kd: f32,
    pub integral: f32,
    pub last_torque: f32,
}

impl PidJoint {
    pub fn new(setpoint_deg: f32, kp: f32, ki: f32, kd: f32) -> Self {
        Self {
            setpoint_rad: setpoint_deg.to_radians(),
            kp,
            ki,
            kd,
            integral: 0.0,
            last_torque: 0.0,
        }
    }

    pub fn reset_integral(&mut self) {
        self.integral = 0.0;
        self.last_torque = 0.0;
    }

    pub fn compute(&mut self, q: f32, dq: f32, dt: f32, tau_max: f32) -> f32 {
        let err = self.setpoint_rad - q;
        let max_int = if self.ki > 1e-4 {
            (tau_max * 0.75) / self.ki
        } else {
            10.0
        };
        if dt > 0.0 {
            self.integral = (self.integral + err * dt).clamp(-max_int, max_int);
        }
        // Derivative on measurement (-kd * dq) avoids derivative kick on setpoint steps
        let tau = (self.kp * err + self.ki * self.integral - self.kd * dq).clamp(-tau_max, tau_max);
        self.last_torque = tau;
        tau
    }
}

/// Coupled 2-link planar manipulator state + two independent PID controllers.
#[derive(Clone, Debug)]
pub struct Arm2dSim {
    pub params: ArmParams,
    pub q1: f32,
    pub q2: f32,
    pub dq1: f32,
    pub dq2: f32,
    pub pid1: PidJoint,
    pub pid2: PidJoint,
    pub gravity_enabled: bool,
    pub time_s: f32,
}

impl Arm2dSim {
    pub fn new() -> Self {
        Self {
            params: ArmParams::default(),
            q1: (-65.0f32).to_radians(),
            q2: 20.0f32.to_radians(),
            dq1: 0.0,
            dq2: 0.0,
            pid1: PidJoint::new(35.0, 28.0, 12.0, 7.0),
            pid2: PidJoint::new(45.0, 18.0, 8.0, 4.5),
            gravity_enabled: true,
            time_s: 0.0,
        }
    }

    pub fn reset_pose(&mut self) {
        self.q1 = (-65.0f32).to_radians();
        self.q2 = 20.0f32.to_radians();
        self.dq1 = 0.0;
        self.dq2 = 0.0;
        self.pid1.reset_integral();
        self.pid2.reset_integral();
        self.time_s = 0.0;
    }

    pub fn apply_disturbance(&mut self) {
        self.dq1 += 3.8;
        self.dq2 -= 5.2;
    }

    /// Euler-Lagrange accelerations `(ddq1, ddq2)` for state `(q1, q2, dq1, dq2)` and torques `(tau1, tau2)`.
    fn accel(&self, q1: f32, q2: f32, dq1: f32, dq2: f32, tau1: f32, tau2: f32) -> (f32, f32) {
        let p = self.params;
        let lc1 = 0.5 * p.l1;
        let lc2 = 0.5 * p.l2;
        let i1 = p.m1 * p.l1 * p.l1 / 12.0;
        let i2 = p.m2 * p.l2 * p.l2 / 12.0;

        let c2 = q2.cos();
        let s2 = q2.sin();

        let m11 = i1 + i2 + p.m1 * lc1 * lc1 + p.m2 * (p.l1 * p.l1 + lc2 * lc2 + 2.0 * p.l1 * lc2 * c2);
        let m12 = i2 + p.m2 * (lc2 * lc2 + p.l1 * lc2 * c2);
        let m22 = i2 + p.m2 * lc2 * lc2;

        // Coriolis & centrifugal terms
        let h = -p.m2 * p.l1 * lc2 * s2;
        let cor1 = h * (2.0 * dq1 * dq2 + dq2 * dq2);
        let cor2 = -h * dq1 * dq1;

        // Gravity torques (q1 = 0 horizontal right, +q1 counter-clockwise up)
        let g = if self.gravity_enabled { p.gravity } else { 0.0 };
        let g1 = (p.m1 * lc1 + p.m2 * p.l1) * g * q1.cos() + p.m2 * lc2 * g * (q1 + q2).cos();
        let g2 = p.m2 * lc2 * g * (q1 + q2).cos();

        let rhs1 = tau1 - cor1 - g1 - p.damping * dq1;
        let rhs2 = tau2 - cor2 - g2 - p.damping * dq2;

        let det = (m11 * m22 - m12 * m12).max(1e-5);
        let ddq1 = (m22 * rhs1 - m12 * rhs2) / det;
        let ddq2 = (-m12 * rhs1 + m11 * rhs2) / det;
        (ddq1, ddq2)
    }

    /// Advance physics & PID controllers by `dt` seconds using 8 RK4 substeps.
    pub fn step(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let substeps = 8;
        let h = dt.min(0.05) / substeps as f32;

        for _ in 0..substeps {
            let tau1 = self.pid1.compute(self.q1, self.dq1, h, self.params.tau_max);
            let tau2 = self.pid2.compute(self.q2, self.dq2, h, self.params.tau_max);

            let (q1, q2, dq1, dq2) = (self.q1, self.q2, self.dq1, self.dq2);
            let (a1, a2) = self.accel(q1, q2, dq1, dq2, tau1, tau2);

            let (k1_q1, k1_q2, k1_v1, k1_v2) = (dq1, dq2, a1, a2);

            let (a1, a2) = self.accel(
                q1 + 0.5 * h * k1_q1,
                q2 + 0.5 * h * k1_q2,
                dq1 + 0.5 * h * k1_v1,
                dq2 + 0.5 * h * k1_v2,
                tau1,
                tau2,
            );
            let (k2_q1, k2_q2, k2_v1, k2_v2) =
                (dq1 + 0.5 * h * k1_v1, dq2 + 0.5 * h * k1_v2, a1, a2);

            let (a1, a2) = self.accel(
                q1 + 0.5 * h * k2_q1,
                q2 + 0.5 * h * k2_q2,
                dq1 + 0.5 * h * k2_v1,
                dq2 + 0.5 * h * k2_v2,
                tau1,
                tau2,
            );
            let (k3_q1, k3_q2, k3_v1, k3_v2) =
                (dq1 + 0.5 * h * k2_v1, dq2 + 0.5 * h * k2_v2, a1, a2);

            let (a1, a2) = self.accel(
                q1 + h * k3_q1,
                q2 + h * k3_q2,
                dq1 + h * k3_v1,
                dq2 + h * k3_v2,
                tau1,
                tau2,
            );
            let (k4_q1, k4_q2, k4_v1, k4_v2) = (dq1 + h * k3_v1, dq2 + h * k3_v2, a1, a2);

            self.q1 = (q1 + (h / 6.0) * (k1_q1 + 2.0 * k2_q1 + 2.0 * k3_q1 + k4_q1))
                .clamp(-PI, PI);
            self.q2 = (q2 + (h / 6.0) * (k1_q2 + 2.0 * k2_q2 + 2.0 * k3_q2 + k4_q2))
                .clamp(-PI, PI);
            self.dq1 = (dq1 + (h / 6.0) * (k1_v1 + 2.0 * k2_v1 + 2.0 * k3_v1 + k4_v1))
                .clamp(-30.0, 30.0);
            self.dq2 = (dq2 + (h / 6.0) * (k1_v2 + 2.0 * k2_v2 + 2.0 * k3_v2 + k4_v2))
                .clamp(-30.0, 30.0);
            self.time_s += h;
        }
    }

    /// Forward kinematics of the end effector `(x, y)` in meters (`+x` right, `+y` up).
    #[cfg(test)]
    pub fn forward_kinematics(&self, q1: f32, q2: f32) -> (f32, f32) {
        let x = self.params.l1 * q1.cos() + self.params.l2 * (q1 + q2).cos();
        let y = self.params.l1 * q1.sin() + self.params.l2 * (q1 + q2).sin();
        (x, y)
    }

    /// Analytical 2-link inverse kinematics for target `(x, y)` in meters.
    /// Chooses the elbow branch closest to the current setpoint `(sp1, sp2)`.
    pub fn solve_ik(&self, x: f32, y: f32) -> (f32, f32) {
        let l1 = self.params.l1;
        let l2 = self.params.l2;
        let max_r = (l1 + l2) * 0.995;
        let min_r = (l1 - l2).abs() + 0.05;
        let r_raw = x.hypot(y).max(1e-5);
        let r = r_raw.clamp(min_r, max_r);
        let sx = x * (r / r_raw);
        let sy = y * (r / r_raw);

        let cos_q2 = ((r * r - l1 * l1 - l2 * l2) / (2.0 * l1 * l2)).clamp(-1.0, 1.0);
        let q2_pos = cos_q2.acos();
        let q2_neg = -q2_pos;

        let branch = |q2: f32| -> (f32, f32) {
            let k1 = l1 + l2 * q2.cos();
            let k2 = l2 * q2.sin();
            let q1 = sy.atan2(sx) - k2.atan2(k1);
            let q1 = wrap_pi(q1);
            (q1, q2)
        };

        let a = branch(q2_pos);
        let b = branch(q2_neg);
        let dist = |(q1, q2): (f32, f32)| {
            (q1 - self.pid1.setpoint_rad).powi(2) + (q2 - self.pid2.setpoint_rad).powi(2)
        };
        if dist(a) <= dist(b) { a } else { b }
    }
}

fn wrap_pi(mut a: f32) -> f32 {
    while a > PI {
        a -= 2.0 * PI;
    }
    while a < -PI {
        a += 2.0 * PI;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_converges_under_gravity() {
        let mut sim = Arm2dSim::new();
        sim.pid1.setpoint_rad = 40.0f32.to_radians();
        sim.pid2.setpoint_rad = -50.0f32.to_radians();
        for _ in 0..600 {
            sim.step(1.0 / 60.0);
        }
        let err1 = (sim.q1 - sim.pid1.setpoint_rad).to_degrees().abs();
        let err2 = (sim.q2 - sim.pid2.setpoint_rad).to_degrees().abs();
        assert!(err1 < 0.5, "joint 1 error too large: {err1} deg");
        assert!(err2 < 0.5, "joint 2 error too large: {err2} deg");
    }

    #[test]
    fn pd_without_integral_sags_under_gravity_while_pid_recovers() {
        let mut sim = Arm2dSim::new();
        sim.pid1 = PidJoint::new(0.0, 20.0, 0.0, 6.0);
        sim.pid2 = PidJoint::new(0.0, 14.0, 0.0, 4.0);
        for _ in 0..400 {
            sim.step(1.0 / 60.0);
        }
        // Horizontal arm with gravity & Ki=0 must sag below 0 deg
        assert!(sim.q1.to_degrees() < -5.0);

        // Enabling integral gain eliminates steady-state gravity sag
        sim.pid1.ki = 10.0;
        sim.pid2.ki = 8.0;
        for _ in 0..600 {
            sim.step(1.0 / 60.0);
        }
        assert!(sim.q1.to_degrees().abs() < 0.5);
        assert!(sim.q2.to_degrees().abs() < 0.5);
    }

    #[test]
    fn inverse_kinematics_matches_forward_kinematics() {
        let sim = Arm2dSim::new();
        let (tx, ty) = (0.9, 0.8);
        let (q1, q2) = sim.solve_ik(tx, ty);
        let (fx, fy) = sim.forward_kinematics(q1, q2);
        assert!((fx - tx).abs() < 1e-4);
        assert!((fy - ty).abs() < 1e-4);
    }
}
